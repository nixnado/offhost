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
    let program = Program::new(program);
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
    if fs::read_link(file).is_ok_and(|dest| dest == program_path) {
        return Ok(());
    }
    // Rewriting an executable on every run costs disk writes and virus scans on Windows.
    #[cfg(not(unix))]
    if program.copied_to(file) {
        return Ok(());
    }
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(failed(error)),
        _ => {}
    }
    #[cfg(unix)]
    let placed = std::os::unix::fs::symlink(program_path, file);
    #[cfg(not(unix))]
    let placed = fs::copy(program_path, file).map(|_| ());
    placed.map_err(failed)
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
        // Replace the directory entry so an existing hard link is never truncated.
        let failed = |e| Error::Io(file.clone(), e);
        if file.exists() {
            fs::remove_file(&file).map_err(failed)?;
        }
        use std::io::Write;
        fs::File::create_new(&file)
            .and_then(|mut f| f.write_all(content.as_bytes()))
            .map_err(failed)?;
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
}
