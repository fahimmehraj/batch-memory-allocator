# batch-memory-allocator

A hole is one free input interval.

## Sharded allocator and scaling experiments

[`sharded::sharded_allocator`](src/sharded.rs) is a separate placement policy.
It counts exact sizes, divides requests among independent parts of the memory
map and fills holes locally. It may reorder requests. It uses the original
parallel allocator above 128 distinct sizes. The original functions remain
available as baselines.

See [algorithm, limitations and Mac results](SHARDED.md) and the
[measurements](results/mac-scoped.csv). From the crate directory on Courant,
choose worker counts within the CPUs assigned to your job.

```sh
cargo test --locked
python3 scripts/scale.py --scale 16 1 2 4 8 16 32 64 > courant.csv
```

The script builds in release mode and runs a fresh Rayon process for each
worker count. The extra tight case has `262144 * scale` requests, so scale 16
gives 4,194,304 requests and 512 logical shards. It leaves the original ten
inputs unchanged. Use `python3 scripts/scale.py --scoped > local.csv` to run
the smaller default suite with plain Rust 2024 and no package downloads.
Python uses only the standard library. Each CSV includes a one-worker run.

Compare `sharded_self` with `parallel_self` for strong scaling. Use
`vs_parallel` for elapsed-time improvement at equal worker counts. Compare
the counts and bytes placed too. The two policies can return different layouts.

## Batch placement

[`batch_allocator`](src/batch.rs) and [`parallel_allocator`](src/parallel.rs)
accept the same inputs and produce the same ordered intervals. Each free
input interval is a separate hole. Both use request order when possible.
For largest request `q`, a hole of length `H` contributes
`max(0, H - q + 1)` safe starting positions. Merging the prefix sums of
request sizes and these capacities assigns consecutive requests to each hole.
The actual allocations start at the left edge and use their exact sizes.

If the last request start exceeds the available positions, the whole batch
is retried in descending power-of-two size classes. Placement within a class
can run in parallel. The next class depends on the preceding class's remaining
space. Equally sized candidate holes are ordered by input index during
matching. A request can be skipped even when a different layout would fit
every request. The tests check that no skipped request fits any final hole.

## Comparing the two baselines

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
