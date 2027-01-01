//! Stand-ins for the C tools of another platform.
//!
//! The command answers under these names when a build script calls them. Supported operations
//! create placeholder outputs or answer tool probes. The files cannot be used in a real build,
//! so offhost keeps its own build folder.

use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Names the file stand-ins note their use in.
pub const LOG: &str = "OFFHOST_LOG";
/// Tells a stand-in where the assumed headers are.
pub const HEADERS: &str = "OFFHOST_HEADERS";
/// Host preprocessor. Defaults to clang on Windows and cc elsewhere.
pub const HOST_CC: &str = "OFFHOST_HOST_CC";

pub(crate) const HOST_PATH: &str = "OFFHOST_HOST_PATH";
/// Set while the host preprocessor runs, so it cannot start a stand-in again.
pub(crate) const PREPROCESSING: &str = "OFFHOST_PREPROCESSING";
pub(crate) const OPENSSL: &str = "openssl 3.0";
const EMPTY_ARCHIVE: &[u8] = b"!<arch>\n";
/// Maximum size of an `@response` file accepted by a stand-in (16 MiB).
const MAX_RESPONSE_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// A stand-in the command can act as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Compiler,
    Archiver,
    Assembler,
    Linker,
    Resources,
    Cmake,
    PkgConfig,
}

pub(crate) const TOOLS: [(Tool, &str); 7] = [
    (Tool::Compiler, "cc"),
    (Tool::Archiver, "ar"),
    (Tool::Assembler, "nasm"),
    (Tool::Linker, "link"),
    (Tool::Resources, "rc"),
    (Tool::Cmake, "cmake"),
    (Tool::PkgConfig, "pkg-config"),
];

impl Tool {
    /// The stand-in a program name asks for, or none for the command's own name.
    pub fn named(program: &OsStr) -> Option<Self> {
        let stem = Path::new(program).file_stem()?.to_str()?;
        // The name build scripts look for on PATH when they are not told of another.
        // Match case-insensitively because Windows callers often pass uppercase `CC.EXE` or `LINK.EXE`.
        if stem.eq_ignore_ascii_case("llvm-rc") {
            return Some(Self::Resources);
        }
        TOOLS
            .iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(stem))
            .map(|(tool, _)| *tool)
    }

    /// Acts as the tool and gives its exit code.
    pub fn run(self, args: &[OsString]) -> i32 {
        match self.act(args) {
            Ok(code) => code,
            Err(error) => {
                eprintln!("offhost stand-in: {error}");
                1
            }
        }
    }

    fn act(self, args: &[OsString]) -> io::Result<i32> {
        // Host build dependencies inherit the same PATH as target scripts.
        let on_path = match self {
            Self::Assembler => Some("nasm"),
            Self::Linker => Some("link.exe"),
            Self::Resources => Some("llvm-rc"),
            _ => None,
        };
        if let Some(name) = on_path
            && let Some(path) = std::env::var_os(HOST_PATH)
            && let Some(host) = std::env::var_os("HOST")
            && std::env::var_os("TARGET").as_ref() == Some(&host)
        {
            return Ok(Command::new(name)
                .args(args)
                .env("PATH", path)
                .env_remove(HOST_PATH)
                .status()?
                .code()
                .unwrap_or(1));
        }
        let expanded;
        let args = match self {
            Self::Compiler | Self::Archiver | Self::Linker | Self::Resources => {
                expanded = expand(args, self == Self::Linker)?;
                &expanded[..]
            }
            _ => args,
        };
        match self {
            Self::Compiler => return compile(args),
            Self::PkgConfig => return pkg_config(args),
            Self::Cmake if has(args, "--version") => println!("cmake version 3.30.0"),
            Self::Cmake => note("cmake")?,
            Self::Archiver => {
                note("C archiver")?;
                if let Some(path) = archive(args) {
                    write(&path, EMPTY_ARCHIVE)?;
                }
            }
            Self::Linker => {
                note("linker")?;
                for path in linked(args) {
                    write(&path, b"")?;
                }
            }
            Self::Assembler if has(args, "-v") || has(args, "-version") => {
                println!("NASM version 2.16.03");
            }
            Self::Assembler => {
                note("assembler")?;
                if let Some(path) = output(args) {
                    write(&path, b"")?;
                }
            }
            // Asked with `/?` to learn whose compiler this is.
            Self::Resources if has(args, "/?") => {
                println!("OVERVIEW: LLVM Resource Converter\n  /no-preprocess");
            }
            Self::Resources => {
                note("resource compiler")?;
                if let Some(path) = output(args) {
                    write(&path, b"")?;
                }
            }
        }
        Ok(0)
    }
}

fn has(args: &[OsString], wanted: &str) -> bool {
    args.iter().any(|argument| argument == wanted)
}

fn write(path: &Path, content: &[u8]) -> io::Result<()> {
    if path.as_os_str() == "-"
        || path == Path::new("/dev/null")
        || path
            .to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("nul") || s.eq_ignore_ascii_case(r"\\.\nul"))
    {
        return Ok(());
    }
    fs::write(path, content)
}

// One append per call. The parent groups events once Cargo has finished.
fn note(what: &str) -> io::Result<()> {
    let Some(log) = std::env::var_os(LOG) else {
        return Ok(());
    };
    let log_path = Path::new(&log);
    crate::environment::reject_non_regular_or_link(log_path)?;
    let mut opts = fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut log = opts.open(log_path)?;
    let mut line = serde_json::to_vec(&(std::env::var("OUT_DIR").ok(), what))?;
    line.push(b'\n');
    log.write_all(&line)
}

fn compile(args: &[OsString]) -> io::Result<i32> {
    if has(args, "-E") || has(args, "/E") || has(args, "-EP") || has(args, "/EP") || has(args, "/P")
    {
        return preprocess(args);
    }
    let sources = args.iter().map(Path::new).filter(|path| is_source(path));
    // With something to compile, `-v` only asks for more output.
    let idle = !has(args, "-c")
        && !has(args, "/c")
        && output(args).is_none()
        && sources.clone().next().is_none();
    if has(args, "--version") || (has(args, "-v") && idle) {
        println!("clang version 19.0.0 (offhost stand-in)");
        return Ok(0);
    }
    note("C compiler")?;
    if let Some(path) = output(args) {
        write(&path, b"")?;
    } else if has(args, "-c") || has(args, "/c") {
        let extension = if has(args, "/c") { "obj" } else { "o" };
        sources
            .filter_map(Path::file_stem)
            .try_for_each(|stem| write(&PathBuf::from(stem).with_extension(extension), b""))?;
    }
    Ok(0)
}

fn is_source(path: &Path) -> bool {
    let known = ["c", "cc", "cpp", "cxx", "m", "mm", "s", "S", "asm"];
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| known.contains(&extension))
}

/// `-o path`, `-opath`, `/Fopath`, `/Fepath`, `/fo path` and their dash forms. The last one
/// counts, as it does for the real tools.
fn output(args: &[OsString]) -> Option<PathBuf> {
    let mut found = None;
    let mut args = args.iter();
    while let Some(argument) = args.next() {
        let Some(text) = argument.to_str() else {
            continue;
        };
        if matches!(
            text,
            "-o" | "/fo" | "-fo" | "/FO" | "/Fo" | "-Fo" | "/Fe" | "-Fe"
        ) {
            found = args.next().map(PathBuf::from).or(found);
            continue;
        }
        for prefix in ["/Fo", "-Fo", "/fo", "-fo", "/Fe", "-Fe"] {
            // `-fomit-frame-pointer` and `-force_load` are not outputs: a path is.
            if let Some(path) = text.strip_prefix(prefix)
                && !path.is_empty()
                && (prefix.contains('F') || Path::new(path).extension().is_some())
            {
                found = Some(PathBuf::from(path.trim_start_matches(':')));
            }
        }
        if let Some(path) = text.strip_prefix("-o")
            && path.contains(['/', '\\', '.'])
        {
            found = Some(PathBuf::from(path));
        }
    }
    found
}

fn archive(args: &[OsString]) -> Option<PathBuf> {
    args.iter().find_map(|argument| {
        let text = argument.to_str()?;
        let path = ["-out:", "/out:", "-OUT:", "/OUT:"]
            .iter()
            .find_map(|prefix| text.strip_prefix(prefix))
            .unwrap_or(text);
        let known = Path::new(path).extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("a") || extension.eq_ignore_ascii_case("lib")
        });
        known.then(|| PathBuf::from(path))
    })
}

/// The files a Windows linker call names with `/OUT:` or `-OUT:`.
fn linked(args: &[OsString]) -> Vec<PathBuf> {
    args.iter()
        .filter_map(|argument| {
            let (flag, path) = argument.to_str()?.split_at_checked(5)?;
            (flag.eq_ignore_ascii_case("/OUT:") || flag.eq_ignore_ascii_case("-OUT:"))
                .then(|| PathBuf::from(path))
        })
        .collect()
}

/// `args` with each `@file` replaced by the arguments in that file. Without such a file the
/// argument stays, as in `-install_name @rpath/a.dylib`, unless one is `required`.
fn expand(args: &[OsString], required: bool) -> io::Result<Vec<OsString>> {
    let mut expanded = Vec::new();
    for argument in args {
        let Some(file) = argument.to_str().and_then(|text| text.strip_prefix('@')) else {
            expanded.push(argument.clone());
            continue;
        };
        match read_response(Path::new(file)) {
            Ok(bytes) => expanded.extend(split(&response(&bytes)).into_iter().map(OsString::from)),
            Err(error) if error.kind() == io::ErrorKind::NotFound && !required => {
                expanded.push(argument.clone());
            }
            Err(error) => return Err(io::Error::new(error.kind(), format!("{file}: {error}"))),
        }
    }
    Ok(expanded)
}

/// The bytes of a response file, which must be a regular file of a sensible size.
fn read_response(file: &Path) -> io::Result<Vec<u8>> {
    crate::environment::reject_non_regular_or_link(file)?;
    let mut bytes = Vec::new();
    fs::File::open(file)?
        .take(MAX_RESPONSE_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RESPONSE_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "response file exceeds maximum allowed size (16 MiB)",
        ));
    }
    Ok(bytes)
}

/// The arguments in a response file, separated by white space outside quotes. Tools disagree on
/// backslashes. Here one is dropped only before a quote or another backslash, so Windows paths
/// are read both plain and escaped.
fn split(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut current: Option<String> = None;
    let mut quote = None;
    let mut letters = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(letter) = letters.next() {
        if quote.is_none() && letter.is_whitespace() {
            found.extend(current.take());
            continue;
        }
        let word = current.get_or_insert_default();
        match letter {
            '\\' => word.push(
                letters
                    .next_if(|next| matches!(next, '\\' | '"' | '\''))
                    .unwrap_or(letter),
            ),
            '"' | '\'' if quote.is_none() => quote = Some(letter),
            _ if quote == Some(letter) => quote = None,
            _ => word.push(letter),
        }
    }
    found.extend(current);
    found
}

/// The text of a response file, which rustc writes as UTF-16 for the Windows linker.
fn response(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

// Only answer the openssl-sys version probe for our own simulated headers.
// Other preprocessing requests must never receive an invented version.
fn uses_headers(args: &[OsString], headers: &Path) -> bool {
    let wanted = crate::environment::normalize_path_key(headers);
    let matches_headers = |p: &Path| crate::environment::normalize_path_key(p) == wanted;
    args.iter().enumerate().any(|(i, arg)| {
        ((arg == "-I" || arg == "/I")
            && args
                .get(i + 1)
                .is_some_and(|p| matches_headers(Path::new(p))))
            || arg
                .to_str()
                .and_then(|s| s.strip_prefix("-I").or_else(|| s.strip_prefix("/I")))
                .filter(|p| !p.is_empty())
                .is_some_and(|p| matches_headers(Path::new(p)))
    })
}

fn openssl_probe(inputs: &[&Path]) -> bool {
    let source = Path::new("build/expando.c");
    let [input] = inputs else { return false };
    std::env::var_os("CARGO_PKG_NAME").as_deref() == Some(OsStr::new("openssl-sys"))
        && fs::canonicalize(input)
            .is_ok_and(|path| fs::canonicalize(source).is_ok_and(|expected| expected == path))
        && fs::read_to_string(source).is_ok_and(|text| {
            text.contains("#include <openssl/opensslv.h>")
            && text.contains("RUST_VERSION_NEW_OPENSSL_")
            && text.contains(
                "NEW_VERSION(OPENSSL_VERSION_MAJOR, OPENSSL_VERSION_MINOR, OPENSSL_VERSION_PATCH)",
            )
        })
}

/// Expand macros with the host compiler when available.
fn preprocess(args: &[OsString]) -> io::Result<i32> {
    if std::env::var_os(PREPROCESSING).is_some() {
        return Err(io::Error::other("recursive offhost preprocessor"));
    }
    // A resource script is expanded only for the resource compiler, whose stand-in ignores what is
    // in it. Its usual headers, such as windows.h, are not on this computer.
    if let Some(script) = resource_script(args) {
        note("resource compiler")?;
        io::stdout().write_all(&fs::read(script)?)?;
        return Ok(0);
    }
    let simulated = std::env::var_os(HEADERS).is_some_and(|h| uses_headers(args, Path::new(&h)));
    if simulated {
        note(OPENSSL)?;
    }
    // Windows looks in the executable's own directory, which contains our cc.exe.
    let default = if cfg!(windows) { "clang" } else { "cc" };
    let host = std::env::var_os(HOST_CC).unwrap_or_else(|| default.into());
    let (flags, inputs) = portable(args);
    let expanded = Command::new(host)
        .env(PREPROCESSING, "1")
        .arg("-E")
        .args(flags)
        .stdin(Stdio::null())
        .output();
    match expanded {
        Ok(result) if result.status.success() => io::stdout().write_all(&result.stdout)?,
        Err(error)
            if error.kind() == io::ErrorKind::NotFound && simulated && openssl_probe(&inputs) =>
        {
            println!("RUST_VERSION_NEW_OPENSSL_3_0_0");
        }
        // The cc crate only asks which compiler family to use for this probe.
        // Arbitrary header expansion must not appear to succeed with that answer.
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                && args.iter().any(|arg| {
                    Path::new(arg).file_name().is_some_and(|name| {
                        name.to_string_lossy().ends_with("detect_compiler_family.c")
                    })
                }) =>
        {
            println!("clang")
        }
        Err(error) => return Err(error),
        Ok(result) => {
            io::stderr().write_all(&result.stderr)?;
            return Err(io::Error::other("host preprocessing failed"));
        }
    }
    Ok(0)
}

/// The script when the file to expand, which comes last, is one for the resource compiler.
fn resource_script(args: &[OsString]) -> Option<&Path> {
    let path = Path::new(args.last()?);
    let known = path.extension()?.eq_ignore_ascii_case("rc");
    (known && !path.to_string_lossy().starts_with('-')).then_some(path)
}

/// Include folders, definitions and source files.
/// Translates MSVC `/I`, `/D` and `/U` flags to `-I`, `-D` and `-U` for the host preprocessor.
fn portable(args: &[OsString]) -> (Vec<OsString>, Vec<&Path>) {
    let mut inputs = Vec::new();
    let mut kept = Vec::new();
    let mut args = args.iter();
    while let Some(argument) = args.next() {
        let text = argument.to_string_lossy();
        if matches!(text.as_ref(), "-I" | "-D" | "-U" | "-isystem" | "-include") {
            kept.push(argument.clone());
            kept.extend(args.next().cloned());
        } else if Path::new(argument).is_absolute() && is_source(Path::new(argument)) {
            // A Unix source such as /Users/me/sample.c also starts with an MSVC switch.
            inputs.push(Path::new(argument));
            kept.push(argument.clone());
        } else if let Some(rest) = text.strip_prefix('/')
            && matches!(rest, "I" | "D" | "U")
        {
            kept.push(OsString::from(format!("-{rest}")));
            kept.extend(args.next().cloned());
        } else if let Some(rest) = text
            .strip_prefix("/I")
            .map(|r| format!("-I{r}"))
            .or_else(|| text.strip_prefix("/D").map(|r| format!("-D{r}")))
            .or_else(|| text.strip_prefix("/U").map(|r| format!("-U{r}")))
        {
            kept.push(OsString::from(rest));
        } else if ["-I", "-D", "-U"].iter().any(|flag| text.starts_with(flag)) {
            kept.push(argument.clone());
        } else if is_source(Path::new(argument)) && !text.starts_with('-') {
            inputs.push(Path::new(argument));
            kept.push(argument.clone());
        }
    }
    (kept, inputs)
}

/// The `pkg-config` options whose value can be the next argument.
const PKG_CONFIG_VALUES: [&str; 8] = [
    "--variable",
    "--define-variable",
    "--atleast-version",
    "--exact-version",
    "--max-version",
    "--atleast-pkgconfig-version",
    "--with-path",
    "--maximum-traverse-depth",
];

/// Says that every library exists, in the lowest version asked for, with nothing to link.
fn pkg_config(args: &[OsString]) -> io::Result<i32> {
    let args: Vec<_> = args
        .iter()
        .map(|argument| argument.to_string_lossy())
        .collect();
    if args.iter().any(|argument| argument == "--version") {
        println!("2.3.0");
        return Ok(0);
    }
    let mut words: Vec<&str> = Vec::new();
    let mut rest = args.iter();
    while let Some(argument) = rest.next() {
        if PKG_CONFIG_VALUES.contains(&argument.as_ref()) {
            rest.next();
        } else if !argument.starts_with("--") {
            words.extend(argument.split_whitespace());
        }
    }
    if let Some(library) = words.first() {
        note(&format!("pkg-config {library}"))?;
    }
    if args.iter().any(|argument| argument == "--modversion") {
        println!("{}", version(&words));
    } else {
        println!();
    }
    Ok(0)
}

/// The version that meets the last lower bound asked for. A longer version sorts after its
/// prefix, so `1.0.1` meets `> 1.0`.
fn version(words: &[&str]) -> String {
    let mut found = None;
    for (at, word) in words.iter().enumerate() {
        if let Some(bound) = words.get(at + 1) {
            match *word {
                ">=" | "=" => found = Some((*bound).to_owned()),
                ">" => found = Some(format!("{bound}.1")),
                _ => {}
            }
        }
    }
    found.unwrap_or_else(|| "99.0.0".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &[&str]) -> Vec<OsString> {
        text.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_tool_names_ask_for_a_stand_in() {
        assert_eq!(Tool::named("/x/cc".as_ref()), Some(Tool::Compiler));
        assert_eq!(Tool::named("CC.EXE".as_ref()), Some(Tool::Compiler));
        assert_eq!(Tool::named("link.exe".as_ref()), Some(Tool::Linker));
        assert_eq!(Tool::named("LINK.EXE".as_ref()), Some(Tool::Linker));
        assert_eq!(Tool::named("/x/llvm-rc".as_ref()), Some(Tool::Resources));
        assert_eq!(Tool::named("LLVM-RC.EXE".as_ref()), Some(Tool::Resources));
        assert_eq!(Tool::named("CMAKE.EXE".as_ref()), Some(Tool::Cmake));
        assert_eq!(Tool::named("/x/cargo-offhost".as_ref()), None);
        assert_eq!(Tool::named("".as_ref()), None);
    }

    #[test]
    fn output_is_found_in_every_form_and_flags_are_not_mistaken_for_it() {
        let found = |list: &[&str]| output(&args(list)).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(found(&["-c", "a.c", "-o", "a.o"]).as_deref(), Some("a.o"));
        assert_eq!(found(&["-o/x/a.o"]).as_deref(), Some("/x/a.o"));
        assert_eq!(found(&["-Foa.obj", "a.c"]).as_deref(), Some("a.obj"));
        assert_eq!(
            found(&["/Fe:probe.exe", "a.c"]).as_deref(),
            Some("probe.exe")
        );
        assert_eq!(found(&["/fo", "a.res"]).as_deref(), Some("a.res"));
        assert_eq!(found(&["-fomit-frame-pointer", "a.c"]), None);
        assert_eq!(found(&["-force", "-c", "a.c"]), None);
        assert_eq!(found(&["-o", "a.o", "-o", "b.o"]).as_deref(), Some("b.o"));
        assert_eq!(found(&["-Foa.obj", "-Fob.obj"]).as_deref(), Some("b.obj"));
    }

    #[test]
    fn pkg_config_versions_meet_the_bound_asked_for() {
        assert_eq!(version(&["foo", ">=", "1.2"]), "1.2");
        assert_eq!(version(&["foo", ">", "1.0"]), "1.0.1");
        assert_eq!(version(&["foo", ">=", "1.0", "foo", "<", "2.0"]), "1.0");
        assert_eq!(version(&["foo"]), "99.0.0");
        assert_eq!(version(&["foo", ">"]), "99.0.0");
    }

    #[test]
    fn archives_and_linked_files_are_found() {
        let found = archive(&args(&["cq", "libx.a", "a.o"])).unwrap();
        assert_eq!(found, Path::new("libx.a"));
        let found = archive(&args(&["-nologo", "-out:x.lib", "a.o"])).unwrap();
        assert_eq!(found, Path::new("x.lib"));
        let found = archive(&args(&["/OUT:FOO.LIB", "a.obj"])).unwrap();
        assert_eq!(found, Path::new("FOO.LIB"));
        assert_eq!(archive(&args(&["s"])), None);

        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("args");
        let text = "\u{feff}\"/NOLOGO\"\r\n\"/OUT:C:\\\\t\\\\a.exe\"\r\n";
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        fs::write(&file, bytes).unwrap();
        let given = args(&[&format!("@{}", file.display()), "/out:b.dll", "-OUT:c.dll"]);
        let listed = linked(&expand(&given, true).unwrap());
        assert_eq!(
            listed,
            ["C:\\t\\a.exe", "b.dll", "c.dll"].map(PathBuf::from)
        );
        // The linker cannot go on without its response file. For others it may be a plain name.
        let missing = args(&["@rpath/offhost-missing"]);
        assert!(expand(&missing, true).is_err());
        assert_eq!(expand(&missing, false).unwrap(), missing);
    }

    #[test]
    fn response_files_are_split_as_the_tools_do() {
        assert_eq!(split("-c a.c\r\n  -o\ta.o\n"), ["-c", "a.c", "-o", "a.o"]);
        assert_eq!(split(r#""-IC:\\a b" 'c d'e"#), [r"-IC:\a b", "c de"]);
        assert_eq!(
            split(r#"C:\t\a.o -DX=\"1\" """#),
            [r"C:\t\a.o", "-DX=\"1\"", ""]
        );
        assert_eq!(split(" \n"), Vec::<String>::new());
    }

    #[test]
    fn preprocessing_drops_the_other_platform() {
        let (kept, _) = portable(&args(&[
            "--target=x86_64-pc-windows-msvc",
            "-m64",
            "-I",
            "inc",
            "-Iother",
            "/I",
            "win_inc",
            "/Iwin_other",
            "-DX=1",
            "/DY=2",
            "/U",
            "OLD",
            "-E",
            "a.c",
        ]));
        assert_eq!(
            kept,
            args(&[
                "-I",
                "inc",
                "-Iother",
                "-I",
                "win_inc",
                "-Iwin_other",
                "-DX=1",
                "-DY=2",
                "-U",
                "OLD",
                "a.c"
            ])
        );
    }

    #[test]
    fn header_detection_accepts_msvc_slash_i() {
        let headers = Path::new("/tmp/offhost/openssl/include");
        assert!(uses_headers(
            &args(&["/I", "/tmp/offhost/openssl/include", "a.c"]),
            headers
        ));
        assert!(uses_headers(
            &args(&["/I/tmp/offhost/openssl/include", "a.c"]),
            headers
        ));
        assert!(!uses_headers(&args(&["/I", "/other", "a.c"]), headers));
    }

    #[test]
    fn an_oversized_response_file_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let huge = folder.path().join("huge.rsp");
        let file = fs::File::create(&huge).unwrap();
        file.set_len(MAX_RESPONSE_FILE_BYTES + 1024).unwrap();
        let err = expand(&args(&[&format!("@{}", huge.display())]), false).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[cfg(unix)]
    #[test]
    fn linked_and_non_regular_response_files_are_refused() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().join("real.rsp");
        fs::write(&real, "/OUT:a.exe\n").unwrap();
        let link = folder.path().join("link.rsp");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        assert!(expand(&args(&[&format!("@{}", link.display())]), false).is_err());
        assert!(expand(&args(&["@/dev/null"]), false).is_err());
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn header_detection_matches_macos_tmp_and_private_tmp() {
        let headers = Path::new("/private/tmp/offhost-test-headers/include");
        assert!(uses_headers(
            &args(&["-I", "/tmp/offhost-test-headers/include", "a.c"]),
            headers
        ));
        assert!(uses_headers(
            &args(&["-I/tmp/offhost-test-headers/include", "a.c"]),
            headers
        ));
    }
}
