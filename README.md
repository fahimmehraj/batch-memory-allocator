# batch-memory-allocator

hole = free region of memory

## Batch placement

[`batch_allocator`](src/batch.rs) and [`parallel_allocator`](src/parallel.rs)
accept the same inputs and produce the same ordered intervals. Each free
input interval is a separate hole. Both use request order when possible.
For largest request `q`, a hole of length `H` contributes
`max(0, H - q + 1)` safe starting positions. Merging the prefix sums of
request sizes and these capacities assigns consecutive requests to each hole.
The actual allocations start at the left edge and use their exact sizes.

If the last request start reaches or exceeds the total capacity, the whole batch
is retried in descending power-of-two size classes. Placement within a class
can run in parallel. The next class depends on the preceding class's remaining
space. Equally sized candidate holes are ordered by input index during
matching. A request can be skipped even when a different layout would fit
every request. The tests check that no skipped request fits any final hole.

The parallel fast path stores a byte offset every 8,192 requests and uses
those checkpoints to find each hole's request range. If the smallest request
exceeds the largest free interval, it returns the unchanged layout. The
size-class fallback computes request prefixes during bucketing and records
ranges of requests assigned to each hole. Both paths write the final
intervals directly into disjoint chunks of the output.

## Measuring self-speedup on all 15 mixed workloads

Run the scaling sweep from the crate directory. Use the worker counts
available to your job. This example matches the inputs used in the
sharded report and benchmarks the parallel allocator on this branch.

```sh
python3 scripts/scale.py --scale 16 1 2 4 8 16 32 64 > scaling.csv
```

The script builds the release example once and starts a fresh process
per worker count, always including one worker. Rayon is the default.
Add `--scoped` for a dependency-free build with Rust 2024 and scoped threads.

The suite includes the ten original `compare` cases and five additional cases.

| Case | Input |
| --- | --- |
| `tight` | 262,144 requests and 32,768 holes per scale unit, each hole 263 bytes. Scale 16 gives 4,194,304 requests and 524,288 holes. The default scale is 4. |
| `irregular` | 262,144 requests of 1–64 bytes and 32,768 holes of 8–518 bytes. |
| `aligned_16` | The irregular workload with every request size and interval endpoint multiplied by 16. |
| `wide_128` | The irregular map with 64 bytes added to every other request. |
| `wide_256` | The same map with a further 128 bytes added to the last two requests in each group of four. |

`parallel_self` is the one-worker parallel median divided by the current
parallel median for the same case. The CSV includes quartiles from nine
trials and fixed one-worker batch and tree baselines. Before timing, each
process checks the full parallel layout against the serial batch layout.
The script also checks layout hashes across worker counts.

## Comparing the two baselines on the original ten cases

Run the seeded mixed-size comparison from the crate directory with
`RAYON_NUM_THREADS=4 cargo run --release --locked --example compare`.
Use 1, 2, 4, or 8 workers on separate runs to measure scaling. The program
compares the two batch layouts before timing, rotates allocator order, and
reports the median of nine trials. Times include constructing and dropping
the output. Inputs and validation are outside the timer.

Each row uses requests from 1 to 64 bytes and equally sized holes separated
by one occupied byte. Check both successful request counts and allocated
bytes before comparing times. The first-fit tree can make different choices.
`vs_tree` and `vs_batch` divide the respective serial times by parallel time.
For self-speedup, divide the one-worker `parallel_ms` by the multiworker
`parallel_ms` for the same input and backend.

For a sweep on a server, build once and run a separate process per worker
count. Adjust the list to the CPUs available to your job. Each CSV contains
the same cases in the same order.

```sh
cargo test --release --locked
cargo build --release --locked --example compare
for p in 1 2 4 8 16 32 64; do
    RAYON_NUM_THREADS=$p target/release/examples/compare > "compare-$p.csv"
done
```

Rayon is the default. The optional standard-library backend creates scoped
threads per phase and sorts leftover candidates serially. To run that
comparison without downloading crates, use a Rust 2024 toolchain.

```sh
mkdir -p target/scoped
rustc --edition=2024 -O --crate-name batch_memory_allocator --crate-type lib src/lib.rs -o target/scoped/libbatch_memory_allocator.rlib
rustc --edition=2024 -O examples/compare.rs --extern batch_memory_allocator=target/scoped/libbatch_memory_allocator.rlib -o target/scoped/compare
BATCH_THREADS=4 target/scoped/compare
```

## Benchmarking

There are four input types to benchmark against.
- `one_hole` consists of one big hole of size n at the end to be filled by n one-byte requests
- `occupied_tail` is the same as one_hole, but now this big hole is at the front of the memory instead of at the end
- `last_hole` consists of holes of size 1, except for the last which is 2*n. Every request is for 2 bytes so only the last hole can accommodate them
- `no_fit` is like the scenario of last_hole but there is no big hole at the end so allocation is not possible

### Run scenarios with `cargo bench --bench allocators`

## Testing

`cargo test`

See [`src/sequential.rs`](src/sequential.rs) for the three main sequential implementations used as a baseline.
