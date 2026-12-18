# Parallel packing by exact size and memory region

This allocator targets large batches with many repeated sizes. The API
returns a memory map and has no request IDs. That makes two requests of the
same size interchangeable. We can split a histogram of requests among workers
without copying or sorting individual request records.

## What the old timings show

In the original results, the 1,024-request `last_hole` case took about
0.096 ms on one worker and 0.371 ms on 64. The 262,144-request version
peaked at 2.78× self-speedup on 16 workers. These sizes exercise very
different amounts of useful work per task.

- The direct path in [parallel.rs](src/parallel.rs) splits its boundary
  search at 512 entries. For `last_hole`, 256 holes give 512 boundaries
  including the sentinel. Doubling the input crosses that threshold, but
  the 4,096-record output and 8,192-record scan thresholds still leave most
  of the work serial. The default `one_hole` cases stay below all three.
  Timing changes there cannot be attributed to more workers doing the work.
- The class path in [classes.rs](src/parallel/classes.rs) repeatedly partitions
  holes, scans arrays and waits between dependent size classes. It also
  builds and redistributes lists of holes serially and grows per-hole vectors.
  The scoped backend creates threads per parallel phase. Rayon reuses workers.
- The saved 1,048,576-request, 2,122-byte-hole case reached 1.88× self-speedup
  at 16 workers and 1.12× at 64. Small tasks, serial phases and memory traffic
  are plausible contributors. Timings alone cannot identify a hardware
  bottleneck or establish whether CPUs were shared.

## How placement works

1. Split the address-ordered map into `S = ceil(max(n,m) / 8192)` contiguous
   shards for `n` requests and `m` intervals. The split stays fixed across
   worker counts. In parallel, summarize free bytes and count exact sizes
   in equally partitioned slices of the requests. These slices only build
   the histogram. They do not bind requests to particular holes.
2. Merge the histograms. A 128-bit mask represents up to 128 distinct
   sizes. Common powers of two can be factored out exactly. Sparse sizes
   use sorted keys. More distinct sizes trigger the original parallel policy.
   If no request fits, copy the map. If the entire batch fits in one hole,
   split the output by rank across workers using runs of equal-sized requests.
3. When demand exceeds free bytes, take the shortest prefix of the requests
   in ascending size order that reaches the byte budget. Hold the rest for
   repair. This favors request count under overload. For each selected size
   with multiplicity `c`, give a shard spanning cumulative free bytes `[a,b)`
   out of `F` the following number of requests.

   ```text
   floor(c * b / F) - floor(c * a / F)
   ```

   The differences sum to exactly `c`. For example, two equally sized shards
   receive two and three copies of a size requested five times.
4. Each shard visits its own holes in address order. Mask off sizes too
   large for the remaining space, take the highest set bit, and pack as many
   copies as fit. A byte per output record stores the key or a tail marker.
   There is no shared mutable hole list.
5. Pool unplaced requests and the ones held back in step 3. In address
   order, revisit only shards whose largest free tail can fit something from
   the pool. Pack those tails with the same rule. Finally split the output
   vector at the plan lengths and emit disjoint slices in parallel.

### Guarantees and limits

Every placement consumes a positive count and fits the current hole. Cursors
move only forward. Occupied intervals and address gaps remain unchanged.
After repair visits or skips a shard, none of the then-pending sizes fits
any of its free space. The pool only shrinks, so the property holds globally
at the end. [The checker](src/checker.rs) verifies the map, multiplicities
and this maximality condition outside the timed region.

This is a greedy heuristic. It can miss a feasible layout. With holes of
lengths 6 and 4 and requests 4, 3, 3, it puts 4 in the first hole and 3 in
the second. Packing 3 + 3 in the first would place all three. The API does
not preserve request order or associate addresses with individual callers.

On the histogram path, for fixed 128-key capacity, work is linear in
`n + m`. Extra storage is `O(128 S + n + m)` including the byte plans.
The implementation has three main parallel phases. It combines summaries,
computes shard offsets and performs repair serially. With dense keys, a
useful bound on the critical path is `O(128 S + ceil(n/S) + L + R)`, where
`L` is the largest local map plus plan and `R` counts records scanned and
written during repair. This excludes runtime scheduling overhead. Skewed
capacity or extensive repair can make the critical path linear. A machine
with more workers than shards cannot use all of them for local packing.

## Benchmark protocol

[The scaling example](examples/scaling.rs) shares the original ten seeded
inputs with `compare`. It adds a larger tight case, irregular holes of
8–518 bytes, the same irregular case scaled to 16-byte units, and overloaded
128- and 256-size cases. The latter exercises fallback. The mixed inputs
use the original generator starting from seed 98372013.

[The runner](scripts/scale.py) launches a new process per pool size.
After a 200 ms warm-up, each case validates outputs and alternates the two
parallel implementations over nine trials. It times construction through
destruction of the output. Input generation, validation and hashing are
outside the timer. The tiny case averages 200 calls per trial. The CSV
reports medians, with the third and seventh sorted samples also recorded
for the new allocator. Serial tree and batch times are measured separately
in the one-worker process and held fixed. The runner checks output hashes
across worker counts and checks the original parallel layout against the
serial batch layout. The two placement policies can differ.

For Courant, use the [README commands](README.md) in an allocation with
enough CPUs and memory. Keep the CPU allocation fixed across the sweep.
Record `rustc -Vv`, `lscpu`, the CPU affinity of the job and whether it spans
sockets. Repeat the sweep to separate run-to-run noise from scaling. Keep
the input size fixed when computing self-speedup. Changing `--scale`
changes only the extra tight case.

## Preliminary Mac results

Apple ARM64, eight logical CPUs reported, Rust 1.100.1, `rustc -O`, standard
library scoped threads. Cargo dependencies were unavailable locally. These
measurements use the same backend for both parallel algorithms. The server
run with Rayon remains a separate experiment.

Across **all five original cases that enter the class path**, going from one
to four workers yielded **1.95×** self-speedup for the sharded allocator and
**1.22×** for the original parallel allocator. At four workers, the sharded
allocator was **11.35× faster** than the original parallel allocator. These
are geometric means of per-case ratios from the [default sweep](results/mac-scoped.csv).
The new version was already 7.08× faster at one worker. Most of the elapsed
time improvement comes from changing the work performed.

![Self-speedup for the five original class cases and the large batch](results/self-speedup.svg)

| Workers | Original self-speedup | Sharded self-speedup | Original time / sharded time |
|---:|---:|---:|---:|
| 1 | 1.00× | 1.00× | 7.08× |
| 2 | 1.16× | 1.55× | 9.48× |
| 4 | 1.22× | 1.95× | 11.35× |
| 8 | 1.07× | 1.77× | 11.67× |

The last ratio improves at eight workers even though both implementations
slow down on average. Compare self-speedup to tell whether more workers help.

### Four-worker results by input

Times are median milliseconds. Each row uses equally sized holes.

| Requests | Holes | Bytes per hole | Original ms | Sharded ms | Original placed | Sharded placed |
|---:|---:|---:|---:|---:|---:|---:|
| 262,144 | 4,096 | 2,122 | 3.224 | 0.303 | 262,144 | 262,144 |
| 262,144 | 32,768 | 305 | 5.419 | 0.450 | 262,144 | 262,144 |
| 262,144 | 32,768 | 263 | 5.901 | 0.496 | 261,772 | 262,144 |
| 262,144 | 131,072 | 62 | 10.751 | 0.906 | 243,966 | 253,915 |
| 1,048,576 | 16,384 | 2,122 | 11.239 | 1.079 | 1,048,576 | 1,048,576 |

In the 62-byte case the new version placed every request small enough to
fit an original hole. Both count and bytes placed match the segment tree.
On the four larger original direct-path cases, the four-worker time advantage
was smaller, 1.46–2.33×, and the original sometimes scaled better. The
1,024-request case used one shard and the serial batch baseline won. On
`wide_256` the extra histogram check made fallback about 2% slower than
calling the original parallel allocator directly at four workers.

### Large-input check

The [second sweep](results/mac-scoped-scale16.csv) changed the extra tight
case to 4,194,304 requests and 524,288 holes of 263 bytes each. The sharded
allocator placed all requests. The original placed 4,186,957.

| Workers | Original ms | Sharded ms | Original self-speedup | Sharded self-speedup |
|---:|---:|---:|---:|---:|
| 1 | 203.473 | 14.786 | 1.00× | 1.00× |
| 2 | 151.038 | 9.107 | 1.35× | 1.62× |
| 4 | 123.444 | 6.858 | 1.65× | 2.16× |
| 8 | 118.074 | 6.453 | 1.72× | 2.29× |

This larger case still benefited from eight workers, with a smaller gain
from four to eight. Writing over four million output intervals is substantial
memory traffic even when placement is cheap. Hardware counters would be needed
to establish bandwidth saturation.
