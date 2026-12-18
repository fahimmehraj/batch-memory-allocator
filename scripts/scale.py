"""Build once, run independent worker pools and emit strong-scaling CSV."""
import argparse
import csv
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def build(scoped):
    if not scoped:
        subprocess.run(["cargo", "build", "--release", "--locked", "--example", "scaling",
                        "--target-dir", "target"], check=True)
        return ROOT / "target/release/examples/scaling"
    path = ROOT / "target/scoped"
    path.mkdir(exist_ok=True, parents=True)
    lib = path / "libbatch_memory_allocator.rlib"
    rust = ["rustc", "--edition=2024", "-O"]
    subprocess.run(rust + ["--crate-name", "batch_memory_allocator", "--crate-type", "lib",
                           "src/lib.rs", "-o", lib], check=True)
    subprocess.run(rust + ["examples/scaling.rs", "--extern",
                           f"batch_memory_allocator={lib}", "-o", path / "scaling"], check=True)
    return path / "scaling"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("workers", type=int, nargs="*", default=[1, 2, 4, 8],
                        help="worker counts, always including a one-worker baseline")
    parser.add_argument("--scoped", action="store_true", help="use rustc without dependencies")
    parser.add_argument("--scale", type=int, default=4,
                        help="multiplier of 262144 for the extra tight case")
    args = parser.parse_args()
    if min([args.scale, *args.workers]) < 1:
        parser.error("scale and worker counts must be positive")
    os.chdir(ROOT)
    exe = build(args.scoped)
    backend = "scoped" if args.scoped else "rayon"
    baseline = {}
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["backend", "case", "workers", "requests", "tree_ms", "batch_ms",
                     "parallel_ms", "sharded_ms", "sharded_q1_ms", "sharded_q3_ms",
                     "parallel_self", "sharded_self", "vs_parallel", "vs_batch", "vs_tree",
                     "tree_count", "batch_count", "sharded_count",
                     "tree_bytes", "batch_bytes", "sharded_bytes", "sharded_hash"])
    for p in sorted({1, *args.workers}):
        print(f"{backend}, {p} workers", file=sys.stderr)
        env = dict(os.environ, BATCH_THREADS=str(p), RAYON_NUM_THREADS=str(p))
        data = subprocess.check_output([exe, str(args.scale)], env=env, text=True)
        rows = {}
        for row in csv.DictReader(data.splitlines()):
            if int(row["workers"]) != p:
                raise RuntimeError(f"expected {p} workers, got {row['workers']}")
            rows.setdefault(row["case"], {})[row["algorithm"]] = row
        if p == 1:
            baseline = rows
        for case, result in rows.items():
            one = baseline[case]
            old, new = result["parallel"], result["sharded"]
            tree, batch = one["tree"], one["batch"]
            if old["hash"] != batch["hash"] or new["hash"] != one["sharded"]["hash"]:
                raise RuntimeError(f"layout changed for {case} at {p} workers")

            def ratio(a, b=new):
                return f"{float(a['ms']) / float(b['ms']):.4f}"

            writer.writerow([backend, case, p, new["requests"], tree["ms"], batch["ms"],
                             old["ms"], new["ms"], new["q1_ms"], new["q3_ms"],
                             ratio(one["parallel"], old), ratio(one["sharded"]),
                             ratio(old), ratio(batch), ratio(tree),
                             tree["count"], batch["count"], new["count"],
                             tree["bytes"], batch["bytes"], new["bytes"], new["hash"]])
        sys.stdout.flush()


if __name__ == "__main__":
    main()
