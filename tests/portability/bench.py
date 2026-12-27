"""Time isolated checks and append completed runs to local benchmark history."""
from datetime import datetime, timezone
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter

from compare import BIN, FIXTURE, ROOT, TARGETS


def sample(folder, jobs):
    command = [BIN, "--parallel", str(jobs), "--json", "--offline",
               "--locked", "--features", "ring,zstd"]
    memory = Path(folder) / "rss"
    if sys.platform == "linux" and Path("/usr/bin/time").exists():
        command = ["/usr/bin/time", "-f", "%M", "-o", memory, *command]
    start = perf_counter()
    run = subprocess.run(command, cwd=FIXTURE, env=dict(os.environ, CARGO_TARGET_DIR=folder),
                         capture_output=True, text=True, timeout=600)
    seconds = perf_counter() - start
    if run.returncode:
        raise SystemExit(run.stderr + run.stdout)
    rows = json.loads(run.stdout)["targets"]
    if sorted(r["target"] for r in rows) != sorted(foreign) or any(
            r["outcome"] != "passed" or not r["checked"] for r in rows):
        raise SystemExit(run.stdout)
    return {"seconds": seconds, "max_rss_kib": int(memory.read_text()) if memory.exists() else None}


rustc = subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
host = next(line.split()[1] for line in rustc if line.startswith("host:"))
foreign = [t for t in TARGETS if t != host]
if len(foreign) != 2:
    raise SystemExit("Run on a reference host")
revision = os.getenv("GITHUB_SHA")
if not revision:
    try:
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT,
                                           stderr=subprocess.DEVNULL, text=True).strip()
    except (OSError, subprocess.CalledProcessError):
        pass
record = {"utc": datetime.now(timezone.utc).isoformat(), "host": host, "rustc": rustc[0],
          "revision": revision, "runs": []}
for jobs in (1, 2):
    with TemporaryDirectory() as folder:
        samples = [sample(folder, jobs) for _ in range(6)]
    cold = samples[0]["seconds"]
    warm = median(s["seconds"] for s in samples[1:])
    peak = max((s["max_rss_kib"] for s in samples if s["max_rss_kib"] is not None), default=None)
    record["runs"].append({"parallel": jobs, "cold_s": cold, "warm_median_s": warm,
                           "peak_rss_kib": peak, "samples": samples})
    print(f"{host} parallel={jobs} cold={cold:.3f}s warm median={warm:.3f}s "
          f"peak RSS={str(peak) + ' KiB' if peak is not None else 'unavailable'}", flush=True)

history = ROOT / "target/benchmarks.jsonl"
with history.open("a", encoding="utf8") as out:
    print(json.dumps(record), file=out)
