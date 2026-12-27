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
SYSTEMS = dict(zip(TARGETS, ("macos", "linux", "windows")))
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
        finished = any(m.get("reason") == "build-finished" and m.get("success") is True
                       for m in messages)
        if run.returncode == 0:
            outcome = "passed" if built and finished and not errors else "unchecked"
        else:
            outcome = "failed" if errors else "unchecked"
    else:
        if not run.stdout:
            raise RuntimeError(run.stderr)
        payload = json.loads(run.stdout)
        if payload["format"] != 2:
            raise ValueError("Unexpected offhost report format")
        report, = payload["targets"]
        if report["target"] != target or run.returncode != {"passed": 0, "failed": 1, "unchecked": 2}[report["outcome"]]:
            raise RuntimeError(report)
        outcome = report["outcome"]
        if outcome == "passed" and "portability bin portability" not in report["checked"]:
            outcome = "unchecked"
        errors = [[d["code"], d["line"]] for d in report["diagnostics"] if d["level"] == "error"]
    if outcome == "unchecked":
        print(run.stderr, run.stdout[-2000:], file=sys.stderr)
    return [outcome, sorted(errors)]


def fixture_id():
    # Text mode normalizes CRLF on Windows.
    files = ("Cargo.toml", "Cargo.lock", "src/main.rs")
    contents = "\0".join((FIXTURE / name).read_text(encoding="utf8") for name in files)
    return hashlib.sha256(contents.encode()).hexdigest()


def expected(target, case, result):
    if "broken" not in case:
        return result == ["passed", []]
    # Agreement between hosts cannot validate a shared error on the wrong line.
    marker = f'let _: u32 = "{SYSTEMS[target]}";'
    source = (FIXTURE / "src/main.rs").read_text(encoding="utf8").splitlines()
    line, = [n for n, text in enumerate(source, 1) if text.strip() == marker]
    return result == ["failed", [["E0308", line]]]


def collect():
    version = subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
    host = next(line.split()[1] for line in version if line.startswith("host:"))
    if host not in TARGETS:
        raise RuntimeError(f"Unsupported reference host {host}")
    output = RESULTS / f"{host}.json"
    output.unlink(missing_ok=True)
    (RESULTS / "compatibility.json").unlink(missing_ok=True)
    results = {"compiler": version[0], "fixture": fixture_id()}
    failed = False
    for target in TARGETS:
        results[target] = {}
        for case in CASES:
            result = measure(target, case, host == target)
            print(host, target, case, result, flush=True)
            results[target][case] = result
            failed |= not expected(target, case, result)
    RESULTS.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(results), encoding="utf8")
    return failed


def compatibility_report(data):
    if set(data) != set(TARGETS):
        raise ValueError("Missing or unexpected reference host")
    if {data[h]["fixture"] for h in TARGETS} != {fixture_id()}:
        raise ValueError("Fixtures differ")
    if len({data[h]["compiler"] for h in TARGETS}) != 1:
        raise ValueError("Rust toolchains differ")
    rows = []
    for target in TARGETS:
        for case in CASES:
            native = data[target][target][case]
            valid = expected(target, case, native)
            mismatches = [h for h in TARGETS if h != target and data[h][target][case] != native]
            rows.append({"target": target, "features": case, "native": native,
                         "cross": {h: data[h][target][case] for h in TARGETS if h != target},
                         "valid_control": valid, "mismatches": mismatches,
                         "matched": valid and not mismatches})
    return {"format": 1, "compiler": data[TARGETS[0]]["compiler"], "fixture": fixture_id(),
            "passed": all(row["matched"] for row in rows), "rows": rows}


def compare(data, output=None):
    report = compatibility_report(data)
    if output is not None:
        output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf8")
    print("| Target | Features | Native build | Cross checks from both other hosts |")
    print("|---|---|---|---|")
    for row in report["rows"]:
        status = "invalid control" if not row["valid_control"] else ", ".join(row["mismatches"]) or "match"
        print(f"| {row['target']} | {row['features']} | {row['native']} | {status} |")
    return not report["passed"]


if __name__ == "__main__":
    if sys.argv[1:] == ["compare"]:
        output = RESULTS / "compatibility.json"
        output.unlink(missing_ok=True)
        data = {h: json.loads((RESULTS / f"{h}.json").read_text(encoding="utf8")) for h in TARGETS}
        sys.exit(compare(data, output))
    sys.exit(collect())
