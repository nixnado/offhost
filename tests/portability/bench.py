"""Compare cold and repeated checks with isolated Cargo outputs and cached sources."""
from compare import BIN, FIXTURE, TARGETS
import json
import os
from statistics import median
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter

host = next(line.split()[1] for line in subprocess.check_output(
    ["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
foreign = [t for t in TARGETS if t != host]
if len(foreign) != 2:
    raise SystemExit("Run on a reference host")
for jobs in (1, 2):
    with TemporaryDirectory() as folder:
        samples = []
        for _ in range(6):
            start = perf_counter()
            run = subprocess.run([BIN, "--parallel", str(jobs), "--json", "--offline",
                                  "--locked", "--features", "ring,zstd"], cwd=FIXTURE,
                                 env=dict(os.environ, CARGO_TARGET_DIR=folder),
                                 capture_output=True, text=True, timeout=600)
            samples.append(perf_counter() - start)
            if run.returncode or sorted(r["target"] for r in json.loads(run.stdout)["targets"]) != sorted(foreign):
                raise SystemExit(run.stderr + run.stdout)
        print(f"{host} parallel={jobs} cold={samples[0]:.3f}s warm median={median(samples[1:]):.3f}s",
              flush=True)
