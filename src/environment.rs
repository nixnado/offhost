//! Target-specific tool installation and build script environment.
use crate::{
    Error,
    standin::{HEADERS, HOST_PATH, LOG, TOOLS, Tool},
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) fn redirected(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Directory junctions can redirect traversal even when is_symlink is false.
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

/// Normalize a path for equality/map-key comparison.
/// - On Windows: strips `\\?\` verbatim prefixes, normalizes `/` to `\`, strips trailing
///   separators (preserving drive roots), and lowercases.
/// - On Apple platforms: resolves existing prefixes via `canonicalize` so `/var` vs `/private/var`,
///   `/tmp` vs `/private/tmp`, and case-insensitive APFS spelling differences compare equal.
pub(crate) fn normalize_path_key(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
            rest.to_owned()
        } else {
            raw.into_owned()
        };
        let normalized = stripped.replace('/', "\\");
        let trimmed = normalized.trim_end_matches('\\');
        if trimmed.len() == 2
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
        {
            return PathBuf::from(format!("{}\\", trimmed.to_lowercase()));
        }
        PathBuf::from(trimmed.to_lowercase())
    }
    #[cfg(target_vendor = "apple")]
    {
        if let Ok(canon) = fs::canonicalize(path) {
            return canon;
        }
        let mut tail = Vec::new();
        let mut cur = path;
        while let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
            let Some(parent) = cur.parent() else {
                break;
            };
            if parent.as_os_str().is_empty() {
                break;
            }
            if let Ok(canon) = fs::canonicalize(parent) {
                let mut out = canon;
                for part in tail.into_iter().rev() {
                    out.push(part);
                }
                return out;
            }
            cur = parent;
        }
        path.to_path_buf()
    }
    #[cfg(not(any(windows, target_vendor = "apple")))]
    {
        path.to_path_buf()
    }
}

/// Atomically replace `dest` with `src`, clearing `readonly` and retrying briefly on transient
/// Windows sharing/access violations (such as antivirus scans).
pub(crate) fn rename_replace(src: &Path, dest: &Path) -> io::Result<()> {
    #[cfg(not(windows))]
    {
        fs::rename(src, dest)
    }
    #[cfg(windows)]
    {
        const ERROR_ACCESS_DENIED: i32 = 5;
        const ERROR_SHARING_VIOLATION: i32 = 32;

        if let Ok(meta) = fs::symlink_metadata(dest) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                // Windows-only: clears FILE_ATTRIBUTE_READONLY (does not affect ACLs or Unix modes).
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = fs::set_permissions(dest, perms);
            }
        }

        let mut delay_ms = 10u64;
        for attempt in 0..6 {
            match fs::rename(src, dest) {
                Ok(()) => return Ok(()),
                Err(e)
                    if attempt < 5
                        && (e.kind() == io::ErrorKind::PermissionDenied
                            || matches!(
                                e.raw_os_error(),
                                Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
                            )) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                    delay_ms = delay_ms.saturating_mul(2);
                }
                Err(e) => return Err(e),
            }
        }
        fs::rename(src, dest)
    }
}

/// Create a unique sibling temporary path in the same directory as `dest`.
pub(crate) fn sibling_temp_path(dest: &Path) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = dest
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "tmp".to_owned());
    dest.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()))
}

// Refuse redirected paths in the tree we own. The Cargo target directory
// itself may be a symlink chosen by the user.
pub(crate) fn reject_link(path: &Path) -> Result<(), Error> {
    match fs::symlink_metadata(path) {
        Ok(meta) if redirected(&meta) => Err(Error::Rust(format!(
            "refusing redirected path {}",
            path.display()
        ))),
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(Error::Io(path.to_owned(), error))
        }
        _ => Ok(()),
    }
}

/// Refuse symlinks, junctions, and non-regular files (such as FIFOs or device nodes) before
/// opening a file we own for reading or appending.
pub(crate) fn reject_non_regular_or_link(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if redirected(&meta) => Err(io::Error::other(format!(
            "refusing redirected path {}",
            path.display()
        ))),
        Ok(meta) if !meta.is_file() => Err(io::Error::other(format!(
            "refusing non-regular file {}",
            path.display()
        ))),
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Create a brand-new sibling temp file with owner-only permissions (`0600`) on Unix.
pub(crate) fn create_new_private(path: &Path) -> io::Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// Sets up the stand-ins and gives the variables that point build scripts for `target` at them.
/// Every variable names the target, so build scripts and macros for this computer keep its tools.
pub(crate) fn stand_ins(
    program: &Path,
    folder: &Path,
    target: &str,
    log: &Path,
) -> Result<BTreeMap<OsString, OsString>, Error> {
    let tools = folder.join("tools");
    reject_link(&tools)?;
    for subdir in [
        "path",
        "openssl",
        "openssl/include",
        "openssl/include/openssl",
        "openssl/lib",
    ] {
        reject_link(&tools.join(subdir))?;
    }
    let path = tools.join("path");
    let headers = tools.join("openssl/include");
    let libraries = tools.join("openssl/lib");
    let suffix = std::env::consts::EXE_SUFFIX;
    // Resolve relative program paths before creating symlinks inside `tools/`, which live in a
    // different directory from the caller's working directory.
    let resolved_program = fs::canonicalize(program).unwrap_or_else(|_| {
        if program.is_relative() {
            std::env::current_dir()
                .map(|cwd| cwd.join(program))
                .unwrap_or_else(|_| program.to_path_buf())
        } else {
            program.to_path_buf()
        }
    });
    let program = Program::new(&resolved_program);
    let place = |file: PathBuf| place(&program, &file).map(|()| file);

    let mut env = BTreeMap::new();
    let mut set = |name: String, value: OsString| {
        env.insert(OsString::from(name), value);
    };
    let under = target.replace(['-', '.'], "_");
    let upper = under.to_uppercase();
    for (tool, name) in TOOLS {
        let variables: &[&str] = match tool {
            Tool::Compiler => &["CC", "CXX"],
            Tool::Archiver => &["AR", "RANLIB"],
            Tool::Resources => &["RC"],
            Tool::Cmake => &["CMAKE"],
            Tool::PkgConfig => &["PKG_CONFIG"],
            // Found on PATH, below.
            Tool::Assembler | Tool::Linker => continue,
        };
        let file = place(tools.join(format!("{name}{suffix}")))?.into_os_string();
        for variable in variables {
            set(format!("{variable}_{under}"), file.clone());
        }
    }
    set(format!("PKG_CONFIG_ALLOW_CROSS_{under}"), "1".into());
    // Without a choice, CMake's helper looks for Visual Studio.
    set(format!("CMAKE_GENERATOR_{under}"), "Ninja".into());
    // Build scripts for this target look for these on PATH: the assembler and the resource
    // compiler by themselves, and the linker when they run rustc for a Windows program. Host
    // build dependencies get the original PATH back.
    if target.ends_with("-msvc") && !cfg!(windows) {
        let names = ["link.exe", "nasm", "llvm-rc"];
        for name in names {
            place(path.join(name))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = fs::symlink_metadata(&path).map_err(|e| Error::Io(path.clone(), e))?;
            if !redirected(&meta) && (meta.permissions().mode() & 0o777) != 0o700 {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
                    .map_err(|e| Error::Io(path.clone(), e))?;
            }
        }
        // This folder precedes every host tool on PATH.
        let entries = fs::read_dir(&path).map_err(|e| Error::Io(path.clone(), e))?;
        for entry in entries {
            let name = entry.map_err(|e| Error::Io(path.clone(), e))?.file_name();
            if !names.iter().any(|known| name == *known) {
                return Err(Error::Rust(format!(
                    "unexpected program in {}",
                    path.display()
                )));
            }
        }
        let rest = std::env::var_os("PATH").unwrap_or_default();
        set(HOST_PATH.into(), rest.clone());
        let all = std::iter::once(path).chain(std::env::split_paths(&rest));
        let all = std::env::join_paths(all)
            .map_err(|_| Error::Rust("the build folder's path cannot be put on PATH".into()))?;
        set("PATH".into(), all);
    }
    openssl(&headers, &libraries)?;
    set(format!("{upper}_OPENSSL_NO_VENDOR"), "1".into());
    set(
        format!("{upper}_OPENSSL_INCLUDE_DIR"),
        headers.clone().into(),
    );
    set(format!("{upper}_OPENSSL_LIB_DIR"), libraries.into());
    set(HEADERS.into(), headers.into());
    set(LOG.into(), log.into());
    Ok(env)
}

/// The command, read at most once however many copies are compared with it.
struct Program<'a> {
    path: &'a Path,
    #[cfg_attr(unix, allow(dead_code))]
    bytes: std::cell::OnceCell<Option<Vec<u8>>>,
}

impl<'a> Program<'a> {
    fn new(path: &'a Path) -> Self {
        Self {
            path,
            bytes: std::cell::OnceCell::new(),
        }
    }

    /// Whether `copy` is already a byte-for-byte copy of the command, and not a link.
    #[cfg_attr(unix, allow(dead_code))]
    fn copied_to(&self, copy: &Path) -> bool {
        let Some(bytes) = self.bytes.get_or_init(|| fs::read(self.path).ok()) else {
            return false;
        };
        fs::symlink_metadata(copy)
            .is_ok_and(|placed| placed.is_file() && placed.len() == bytes.len() as u64)
            && fs::read(copy).is_ok_and(|now| now == *bytes)
    }
}

/// Makes `file` run the command.
fn place(program: &Program, file: &Path) -> Result<(), Error> {
    let program_path = program.path;
    let failed = |error| Error::Io(file.to_owned(), error);
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(failed)?;
    }
    #[cfg(unix)]
    {
        if fs::read_link(file).is_ok_and(|dest| dest == program_path) {
            return Ok(());
        }
        // Replace atomically via sibling temp symlink + rename so there is never a window where
        // the stand-in binary is missing.
        let temp = sibling_temp_path(file);
        if let Err(error) = std::os::unix::fs::symlink(program_path, &temp) {
            let _ = fs::remove_file(&temp);
            return Err(failed(error));
        }
        if let Err(error) = fs::rename(&temp, file) {
            let _ = fs::remove_file(&temp);
            return Err(failed(error));
        }
        Ok(())
    }
    // Rewriting an executable on every run costs disk writes and virus scans on Windows.
    #[cfg(not(unix))]
    {
        reject_link(file)?;
        if program.copied_to(file) {
            return Ok(());
        }
        let temp = sibling_temp_path(file);
        if let Err(error) = fs::copy(program_path, &temp) {
            let _ = fs::remove_file(&temp);
            return Err(failed(error));
        }
        if let Err(error) = rename_replace(&temp, file) {
            let _ = fs::remove_file(&temp);
            return Err(failed(error));
        }
        Ok(())
    }
}

/// Headers and libraries that say OpenSSL 3.0 is installed. Its Rust bindings only read the
/// version and which features are switched off.
fn openssl(headers: &Path, libraries: &Path) -> Result<(), Error> {
    let folder = headers.join("openssl");
    let version = "#define OPENSSL_VERSION_MAJOR 3\n#define OPENSSL_VERSION_MINOR 0\n\
                   #define OPENSSL_VERSION_PATCH 0\n#define OPENSSL_VERSION_NUMBER 0x30000000L\n\
                   #define OPENSSL_VERSION_STR \"3.0.0\"\n#define OPENSSL_FULL_VERSION_STR \"3.0.0\"\n";
    let mut files = vec![
        (folder.join("opensslv.h"), version),
        (
            folder.join("opensslconf.h"),
            "#define OPENSSL_CONFIGURED_API 30000\n",
        ),
    ];
    for name in ["libssl.a", "libcrypto.a", "libssl.lib", "libcrypto.lib"] {
        files.push((libraries.join(name), "!<arch>\n"));
    }
    for folder in [folder.as_path(), libraries] {
        fs::create_dir_all(folder).map_err(|error| Error::Io(folder.to_owned(), error))?;
    }
    for (file, content) in files {
        reject_link(&file)?;
        // A new time on an unchanged file would make cargo run build scripts again.
        if fs::read(&file).is_ok_and(|now| now == content.as_bytes()) {
            continue;
        }
        // Replace the directory entry atomically so an existing hard link is never truncated.
        let failed = |e| Error::Io(file.clone(), e);
        let temp = sibling_temp_path(&file);
        use std::io::Write;
        let write_result =
            create_new_private(&temp).and_then(|mut f| f.write_all(content.as_bytes()));
        if let Err(error) = write_result {
            let _ = fs::remove_file(&temp);
            return Err(failed(error));
        }
        if let Err(error) = rename_replace(&temp, &file) {
            let _ = fs::remove_file(&temp);
            return Err(failed(error));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_identical_copy_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("program");
        let copy = folder.path().join("copy");
        fs::write(&program, b"new build").unwrap();
        let command = Program::new(&program);
        assert!(!command.copied_to(&copy), "missing copy");
        fs::write(&copy, b"old build").unwrap();
        assert!(!command.copied_to(&copy), "same size, other bytes");
        fs::write(&copy, b"older").unwrap();
        assert!(!command.copied_to(&copy), "other size");
        fs::copy(&program, &copy).unwrap();
        assert!(command.copied_to(&copy));
        // The command is read once and compared with every copy.
        fs::write(&program, b"replaced!").unwrap();
        assert!(command.copied_to(&copy));
    }

    #[cfg(unix)]
    #[test]
    fn unix_place_replaces_symlink_atomically_without_stale_temps() {
        let folder = tempfile::tempdir().unwrap();
        let prog_a = folder.path().join("offhost-a");
        let prog_b = folder.path().join("offhost-b");
        fs::write(&prog_a, b"a").unwrap();
        fs::write(&prog_b, b"b").unwrap();
        let slot = folder.path().join("tools/cc");

        place(&Program::new(&prog_a), &slot).unwrap();
        assert_eq!(fs::read_link(&slot).unwrap(), prog_a);

        // Replacing with a new target updates atomically and leaves no temp files behind.
        place(&Program::new(&prog_b), &slot).unwrap();
        assert_eq!(fs::read_link(&slot).unwrap(), prog_b);
        let entries: Vec<_> = fs::read_dir(slot.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![OsString::from("cc")]);
    }

    #[test]
    fn reject_non_regular_or_link_allows_regular_and_missing_and_rejects_bad_paths() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("missing.log");
        assert!(reject_non_regular_or_link(&missing).is_ok());

        let regular = folder.path().join("regular.log");
        fs::write(&regular, b"ok").unwrap();
        assert!(reject_non_regular_or_link(&regular).is_ok());

        // Directories are not regular files.
        let dir = folder.path().join("dir");
        fs::create_dir(&dir).unwrap();
        assert!(reject_non_regular_or_link(&dir).is_err());

        #[cfg(unix)]
        {
            // Symlinks and special device nodes must be rejected.
            let link = folder.path().join("link.log");
            std::os::unix::fs::symlink(&regular, &link).unwrap();
            assert!(reject_non_regular_or_link(&link).is_err());
            assert!(reject_non_regular_or_link(Path::new("/dev/null")).is_err());
        }
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn apple_normalize_path_key_unifies_private_symlinks_and_dangling_tails() {
        let dir = tempfile::tempdir().unwrap();
        let leaf = dir.path().join("file.txt");
        fs::write(&leaf, b"ok").unwrap();

        // `/tmp` and `/private/tmp` (and `/var` vs `/private/var`) must normalize identically
        // for both existing and not-yet-created descendants.
        assert_eq!(
            normalize_path_key(Path::new("/tmp")),
            normalize_path_key(Path::new("/private/tmp"))
        );
        assert_eq!(
            normalize_path_key(Path::new("/tmp/offhost-nonexistent-child/sub")),
            normalize_path_key(Path::new("/private/tmp/offhost-nonexistent-child/sub"))
        );
        assert_eq!(
            normalize_path_key(Path::new("/var/folders")),
            normalize_path_key(Path::new("/private/var/folders"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn stand_ins_resolves_relative_program_and_rejects_unexpected_path_entries() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-offhost");
        fs::write(&bin, b"#!/bin/sh\n").unwrap();
        let target_dir = dir.path().join("target/x86_64-pc-windows-msvc");
        let log = target_dir.join("stand-ins.log");
        fs::create_dir_all(&target_dir).unwrap();

        // Positive: stand_ins places working symlinks and sets up PATH for -msvc targets.
        let env = stand_ins(&bin, &target_dir, "x86_64-pc-windows-msvc", &log).unwrap();
        let cc_path = PathBuf::from(
            env.get(std::ffi::OsStr::new("CC_x86_64_pc_windows_msvc"))
                .unwrap(),
        );
        assert!(
            cc_path.is_file(),
            "stand-in symlink must resolve to target binary"
        );

        // Negative: an unexpected program planted in tools/path must be rejected.
        fs::write(target_dir.join("tools/path/evil"), b"#!/bin/sh\n").unwrap();
        assert!(stand_ins(&bin, &target_dir, "x86_64-pc-windows-msvc", &log).is_err());
    }
}
