"""Collect native and cross results separately, then compare all six directions."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
FIXTURE = Path(__file__).resolve().parent
TARGETS = ("aarch64-apple-darwin", "x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc")
CASES = ("ring", "zstd", "ring,zstd,broken")
RESULTS = ROOT / "target" / "comparison"
BIN = ROOT / "target/debug" / ("cargo-offhost.exe" if os.name == "nt" else "cargo-offhost")


def measure(target, features, native):
    args = ["--target", target, "--features", features, "--locked"]
    command = ["cargo", "build", "--message-format=json"] if native else [BIN, "--json"]
    run = subprocess.run(command + args, cwd=FIXTURE, capture_output=True, encoding="utf8",
                         errors="replace", timeout=600)
    if native:
        messages = [json.loads(line) for line in run.stdout.splitlines()]
        built = any(m.get("target", {}).get("name") == "portability" and m.get("executable")
                    for m in messages)
        errors = []
        for m in messages:
            if m.get("reason") == "compiler-message" and m["message"]["level"] == "error":
                diagnostic = m["message"]
                for span in diagnostic["spans"]:
                    if span["is_primary"] and m["target"]["name"] == "portability":
                        errors.append([diagnostic["code"]["code"], span["line_start"]])
        outcome = "passed" if run.returncode == 0 and built else "failed" if errors else "unchecked"
    else:
        if not run.stdout:
            raise RuntimeError(run.stderr)
        report, = json.loads(run.stdout)["targets"]
        if report["target"] != target or run.returncode != {"passed": 0, "failed": 1, "unchecked": 2}[report["outcome"]]:
            raise RuntimeError(report)
        outcome = report["outcome"]
        errors = [[d["code"], d["line"]] for d in report["diagnostics"] if d["level"] == "error"]
    if outcome == "unchecked":
        print(run.stderr, run.stdout[-2000:], file=sys.stderr)
    return [outcome, sorted(errors)]


def fixture_id():
    # Text mode normalizes CRLF on Windows.
    files = ("Cargo.toml", "Cargo.lock", "src/main.rs")
    contents = "\0".join((FIXTURE / name).read_text(encoding="utf8") for name in files)
    return hashlib.sha256(contents.encode()).hexdigest()


def expected(case, result):
    if "broken" not in case:
        return result == ["passed", []]
    outcome, errors = result
    return (outcome == "failed" and len(errors) == 1
            and errors[0][0] == "E0308" and isinstance(errors[0][1], int))


def collect():
    version = subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
    host = next(line.split()[1] for line in version if line.startswith("host:"))
    if host not in TARGETS:
        raise RuntimeError(f"Unsupported reference host {host}")
    results = {"compiler": version[0], "fixture": fixture_id()}
    failed = False
    for target in TARGETS:
        results[target] = {}
        for case in CASES:
            result = measure(target, case, host == target)
            print(host, target, case, result, flush=True)
            results[target][case] = result
            failed |= not expected(case, result)
    RESULTS.mkdir(parents=True, exist_ok=True)
    (RESULTS / f"{host}.json").write_text(json.dumps(results), encoding="utf8")
    return failed


def compare(data):
    if {data[h]["fixture"] for h in TARGETS} != {fixture_id()}:
        raise ValueError("Fixtures differ")
    if len({data[h]["compiler"] for h in TARGETS}) != 1:
        raise ValueError("Rust toolchains differ")
    print("| Target | Features | Native build | Cross checks from both other hosts |")
    print("|---|---|---|---|")
    failed = False
    for target in TARGETS:
        for case in CASES:
            native = data[target][target][case]
            valid = expected(case, native)
            mismatches = [h for h in TARGETS if h != target and data[h][target][case] != native]
            status = "invalid control" if not valid else ", ".join(mismatches) or "match"
            print(f"| {target} | {case} | {native} | {status} |")
            failed |= not valid or bool(mismatches)
    return failed


if __name__ == "__main__":
    if sys.argv[1:] == ["compare"]:
        sys.exit(compare({h: json.loads((RESULTS / f"{h}.json").read_text()) for h in TARGETS}))
    sys.exit(collect())
