"""Build a local binary archive. No publishing or network upload."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tarfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
LINUX = "x86_64-unknown-linux-musl"
TARGETS = ("x86_64-pc-windows-msvc", LINUX, "aarch64-apple-darwin")


def output(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def main():
    host = next(line.split()[1] for line in output("rustc", "-vV").splitlines()
                if line.startswith("host:"))
    # A GNU build needs at least the C library of the computer that built it. A musl build is
    # static, so one archive runs on any x86-64 Linux, this one included.
    native = LINUX if host == "x86_64-unknown-linux-gnu" else host
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=TARGETS, default=native)
    target = parser.parse_args().target
    if target not in TARGETS:
        parser.error("Choose a supported target with --target")
    metadata = json.loads(output("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"))
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "offhost")
    subprocess.run(["cargo", "build", "--release", "--locked", "--target", target,
                    "--bin", "cargo-offhost"], cwd=ROOT, check=True)
    windows = target.endswith("windows-msvc")
    name = "cargo-offhost.exe" if windows else "cargo-offhost"
    binary = Path(metadata["target_directory"]) / target / "release" / name
    if target == native:
        if output(binary, "--version") != f"offhost {version}":
            raise SystemExit("Unexpected version from native binary")
    else:
        print(f"Cross-compiled for {target}. Native execution is unverified.")
    folder = ROOT / "target" / "dist"
    folder.mkdir(parents=True, exist_ok=True)
    stem = f"offhost-{version}-{target}"
    archive = folder / (stem + (".zip" if windows else ".tar.gz"))
    files = {name: binary.read_bytes()}
    for doc in ("LICENSE", "README.md", "USECASES.md", "SECURITY.md", "CHANGELOG.md",
                "COMPATIBILITY.md", "CONTRIBUTING.md", "CODE_OF_CONDUCT.md", "INTEGRATIONS.md", "docs/demo.gif",
                "editors/vscode/README.md", ".vscode/tasks.json", "tests/cli/real_crates.rs",
                "tests/portability/Cargo.toml", "tests/portability/Cargo.lock",
                "tests/portability/src/main.rs"):
        files[doc] = (ROOT / doc).read_bytes()
    if windows:
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
            for path, data in files.items():
                bundle.writestr(f"{stem}/{path}", data)
    else:
        with tarfile.open(archive, "w:gz") as bundle:
            for path, data in files.items():
                entry = tarfile.TarInfo(f"{stem}/{path}")
                entry.size = len(data)
                entry.mode = 0o755 if path == name else 0o644
                bundle.addfile(entry, io.BytesIO(data))
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    archive.with_name(archive.name + ".sha256").write_bytes(f"{digest}  {archive.name}\n".encode())
    print(archive)


if __name__ == "__main__":
    main()
