# Sharded allocator CPU scaling benchmark

Measured on 2026-12-18T20:16:00+00:00. All workloads and algorithm code originate in the attached `sharded.zip`. Source files under `src/` are byte identical to the attachment; hashes are in `source_sha256.json`. Existing benchmark inputs/results elsewhere on the server were not used.

## Measurement method

- AMD Opteron 6272 server: 64 CPUs, four sockets, eight NUMA nodes; 251 GiB RAM. Rust 1.97.1, Cargo release defaults, Rayon 1.12.0. Compiler and CPU details are in `metadata.json`.
- Requested worker counts: 1, 4, 8, 16, 32, 64. Each process uses `RAYON_NUM_THREADS=P` and `taskset -c 0-(P-1)`, restricting it to P CPUs. CPUs 0–15 occupy one socket; 32/64 CPUs span sockets. Threads are not individually pinned. Input initialization is serial; the OS controls NUMA placement. This is a shared server, without exclusive CPU reservation.
- Three sweeps with a fresh process for each count, nine trials per algorithm/case/process. Sweep 1 uses ascending counts; sweeps 2–3 shuffle the order reproducibly (orders saved in metadata). Runs are sequential; benchmark processes never overlap.
- Each table entry is **median milliseconds per allocator call (self-speedup)** over 27 trial values. Self-speedup is `median time at 1 CPU / median time at P CPUs`, for the same algorithm and fixed input. A value below 1 indicates slowdown.
- Each trial averages 200 calls when the workload has fewer than 2,000 requests; other trials time one call. Result construction and destruction are timed. Input generation, validation and hashing are outside timing. The supplied harness warms up for 200 ms and alternates parallel/sharded order. File writes occur after timing.
- `examples/scaling.rs` supplies ten seeded original inputs plus five extensions. Its extra tight input uses supported `scale=16`: 4,194,304 requests and 524,288 holes. Other mixed inputs are unchanged. Case names encode request count n, hole count h and hole length len; irregular/aligned/wide cases have 262,144 requests and 32,768 holes.
- The four uniform generators come from `benches/allocators.rs`: one_hole, occupied_tail, last_hole, no_fit. Their original default request sizes are 256, 512 and 1,024; the same generators also run at 262,144 for scaling. Blocks/holes equal requests where applicable. The uniform cases use the same nine-trial timer as the mixed cases, rather than Criterion's statistical estimator. The `naive` and `blocks` sequential algorithms are not timed; the supplied scaling harness's `batch` and `tree` serial baselines are recorded at 1 CPU.

## Validation

All 14 supplied unit tests passed at each of the six CPU counts (84 test executions). Every measured configuration passed the supplied maximality checker. Counts, bytes and output hashes were identical for each algorithm across all CPU counts and repetitions. The original parallel allocator's output matched the serial batch allocator. Sharded and original parallel implement different placement policies and may place different counts/bytes; see `placements.csv` when comparing their times. The checker establishes a valid maximal placement, not globally optimal packing.

## Sharded allocator: milliseconds (self-speedup)

![Large tight workload elapsed time and self-speedup](scaling.png)

### Fifteen supplied mixed workloads

| Case | 1 CPU | 4 CPUs | 8 CPUs | 16 CPUs | 32 CPUs | 64 CPUs |
|---|---:|---:|---:|---:|---:|---:|
| n1024_h16_len2239 | 0.019638 (1.000×) | 0.019329 (1.016×) | 0.019288 (1.018×) | 0.019340 (1.015×) | 0.019081 (1.029×) | 0.019335 (1.016×) |
| n262144_h1_len8912959 | 4.331626 (1.000×) | 1.262195 (3.432×) | 0.827734 (5.233×) | 0.775556 (5.585×) | 0.940478 (4.606×) | 0.980296 (4.419×) |
| n262144_h4096_len2239 | 3.011516 (1.000×) | 1.264037 (2.382×) | 0.920761 (3.271×) | 1.068788 (2.818×) | 1.318259 (2.284×) | 1.536626 (1.960×) |
| n262144_h4096_len2122 | 3.056061 (1.000×) | 1.338630 (2.283×) | 0.963081 (3.173×) | 1.025609 (2.980×) | 1.458298 (2.096×) | 2.046066 (1.494×) |
| n262144_h32768_len335 | 5.670280 (1.000×) | 2.251418 (2.519×) | 1.596892 (3.551×) | 1.428914 (3.968×) | 1.671897 (3.392×) | 1.884813 (3.008×) |
| n262144_h32768_len305 | 5.826242 (1.000×) | 2.412800 (2.415×) | 1.765497 (3.300×) | 1.773279 (3.286×) | 2.334411 (2.496×) | 2.622191 (2.222×) |
| n262144_h32768_len263 | 6.063993 (1.000×) | 2.511844 (2.414×) | 1.818645 (3.334×) | 1.830876 (3.312×) | 2.273529 (2.667×) | 2.640563 (2.296×) |
| n262144_h131072_len62 | 15.282530 (1.000×) | 8.879639 (1.721×) | 6.366380 (2.401×) | 5.490674 (2.783×) | 6.182439 (2.472×) | 5.644745 (2.707×) |
| n1048576_h16384_len2239 | 12.604124 (1.000×) | 5.738212 (2.197×) | 4.868397 (2.589×) | 3.884606 (3.245×) | 4.124616 (3.056×) | 3.515849 (3.585×) |
| n1048576_h16384_len2122 | 12.547558 (1.000×) | 5.702831 (2.200×) | 4.876594 (2.573×) | 3.786647 (3.314×) | 4.127618 (3.040×) | 3.597912 (3.487×) |
| tight_n4194304_h524288_len263 | 138.723181 (1.000×) | 70.819267 (1.959×) | 62.609659 (2.216×) | 52.514978 (2.642×) | 63.367095 (2.189×) | 60.799215 (2.282×) |
| irregular | 6.346991 (1.000×) | 2.505161 (2.534×) | 1.818093 (3.491×) | 1.867597 (3.398×) | 2.601248 (2.440×) | 3.224462 (1.968×) |
| aligned_16 | 6.425959 (1.000×) | 2.509782 (2.560×) | 1.847512 (3.478×) | 1.905987 (3.371×) | 2.800513 (2.295×) | 2.991347 (2.148×) |
| wide_128 | 7.253739 (1.000×) | 3.253291 (2.230×) | 2.691067 (2.695×) | 2.322102 (3.124×) | 3.435009 (2.112×) | 4.149519 (1.748×) |
| wide_256 | 43.875914 (1.000×) | 33.239321 (1.320×) | 30.910536 (1.419×) | 36.654568 (1.197×) | 50.599412 (0.867×) | 62.925487 (0.697×) |

### Supplied uniform generators: default sizes and larger scaling size

| Case | 1 CPU | 4 CPUs | 8 CPUs | 16 CPUs | 32 CPUs | 64 CPUs |
|---|---:|---:|---:|---:|---:|---:|
| uniform_one_hole_n256 | 0.006288 (1.000×) | 0.006262 (1.004×) | 0.006249 (1.006×) | 0.006260 (1.004×) | 0.006317 (0.995×) | 0.006329 (0.994×) |
| uniform_occupied_tail_n256 | 0.012252 (1.000×) | 0.012193 (1.005×) | 0.012097 (1.013×) | 0.012250 (1.000×) | 0.012197 (1.005×) | 0.012212 (1.003×) |
| uniform_last_hole_n256 | 0.019120 (1.000×) | 0.019060 (1.003×) | 0.019145 (0.999×) | 0.019132 (0.999×) | 0.019191 (0.996×) | 0.019029 (1.005×) |
| uniform_no_fit_n256 | 0.010039 (1.000×) | 0.010237 (0.981×) | 0.010253 (0.979×) | 0.010144 (0.990×) | 0.010307 (0.974×) | 0.010324 (0.972×) |
| uniform_one_hole_n512 | 0.010062 (1.000×) | 0.009883 (1.018×) | 0.009923 (1.014×) | 0.010054 (1.001×) | 0.010039 (1.002×) | 0.009932 (1.013×) |
| uniform_occupied_tail_n512 | 0.021665 (1.000×) | 0.021665 (1.000×) | 0.021611 (1.003×) | 0.021676 (1.000×) | 0.021790 (0.994×) | 0.021737 (0.997×) |
| uniform_last_hole_n512 | 0.035675 (1.000×) | 0.035503 (1.005×) | 0.035468 (1.006×) | 0.035606 (1.002×) | 0.035565 (1.003×) | 0.035617 (1.002×) |
| uniform_no_fit_n512 | 0.018155 (1.000×) | 0.018308 (0.992×) | 0.018209 (0.997×) | 0.018430 (0.985×) | 0.018532 (0.980×) | 0.018466 (0.983×) |
| uniform_one_hole_n1024 | 0.017478 (1.000×) | 0.017374 (1.006×) | 0.017054 (1.025×) | 0.017334 (1.008×) | 0.017368 (1.006×) | 0.017185 (1.017×) |
| uniform_occupied_tail_n1024 | 0.040903 (1.000×) | 0.040555 (1.009×) | 0.040517 (1.010×) | 0.040461 (1.011×) | 0.040654 (1.006×) | 0.040615 (1.007×) |
| uniform_last_hole_n1024 | 0.068391 (1.000×) | 0.067918 (1.007×) | 0.068242 (1.002×) | 0.067942 (1.007×) | 0.068169 (1.003×) | 0.068186 (1.003×) |
| uniform_no_fit_n1024 | 0.034420 (1.000×) | 0.064152 (0.537×) | 0.034695 (0.992×) | 0.034526 (0.997×) | 0.034352 (1.002×) | 0.034555 (0.996×) |
| uniform_one_hole_n262144 | 4.063774 (1.000×) | 1.154418 (3.520×) | 0.688745 (5.900×) | 0.584324 (6.955×) | 1.049763 (3.871×) | 1.060828 (3.831×) |
| uniform_occupied_tail_n262144 | 11.004168 (1.000×) | 3.519705 (3.126×) | 2.501462 (4.399×) | 1.937613 (5.679×) | 2.442562 (4.505×) | 2.206654 (4.987×) |
| uniform_last_hole_n262144 | 17.433540 (1.000×) | 6.832263 (2.552×) | 4.619200 (3.774×) | 3.769551 (4.625×) | 4.521865 (3.855×) | 4.304345 (4.050×) |
| uniform_no_fit_n262144 | 10.424952 (1.000×) | 4.603890 (2.264×) | 3.367552 (3.096×) | 3.207981 (3.250×) | 4.239469 (2.459×) | 4.253122 (2.451×) |

## Original parallel allocator: milliseconds (self-speedup)

### Fifteen supplied mixed workloads

| Case | 1 CPU | 4 CPUs | 8 CPUs | 16 CPUs | 32 CPUs | 64 CPUs |
|---|---:|---:|---:|---:|---:|---:|
| n1024_h16_len2239 | 0.017251 (1.000×) | 0.017595 (0.980×) | 0.017177 (1.004×) | 0.017044 (1.012×) | 0.017282 (0.998×) | 0.017157 (1.005×) |
| n262144_h1_len8912959 | 4.599430 (1.000×) | 1.893918 (2.429×) | 1.412211 (3.257×) | 1.511155 (3.044×) | 2.424489 (1.897×) | 3.041342 (1.512×) |
| n262144_h4096_len2239 | 5.474046 (1.000×) | 2.607914 (2.099×) | 2.161209 (2.533×) | 2.438840 (2.245×) | 3.672862 (1.490×) | 4.765929 (1.149×) |
| n262144_h4096_len2122 | 19.957920 (1.000×) | 16.263681 (1.227×) | 12.990916 (1.536×) | 15.657956 (1.275×) | 21.210147 (0.941×) | 26.007311 (0.767×) |
| n262144_h32768_len335 | 9.412209 (1.000×) | 4.145475 (2.270×) | 3.346411 (2.813×) | 3.627411 (2.595×) | 5.513794 (1.707×) | 6.252629 (1.505×) |
| n262144_h32768_len305 | 46.449810 (1.000×) | 33.282625 (1.396×) | 28.678082 (1.620×) | 30.245284 (1.536×) | 38.456364 (1.208×) | 44.083007 (1.054×) |
| n262144_h32768_len263 | 56.180094 (1.000×) | 45.180019 (1.243×) | 39.177265 (1.434×) | 42.287114 (1.329×) | 52.298854 (1.074×) | 59.006767 (0.952×) |
| n262144_h131072_len62 | 98.026245 (1.000×) | 84.460839 (1.161×) | 78.548363 (1.248×) | 85.739920 (1.143×) | 104.050860 (0.942×) | 117.392350 (0.835×) |
| n1048576_h16384_len2239 | 22.167678 (1.000×) | 11.635834 (1.905×) | 10.281623 (2.156×) | 9.480332 (2.338×) | 11.958629 (1.854×) | 11.302768 (1.961×) |
| n1048576_h16384_len2122 | 83.100545 (1.000×) | 43.345384 (1.917×) | 39.500954 (2.104×) | 41.886146 (1.984×) | 48.489691 (1.714×) | 59.800262 (1.390×) |
| tight_n4194304_h524288_len263 | 1284.391996 (1.000×) | 864.326076 (1.486×) | 669.870268 (1.917×) | 656.438336 (1.957×) | 710.112329 (1.809×) | 708.549108 (1.813×) |
| irregular | 58.286437 (1.000×) | 45.905921 (1.270×) | 39.839184 (1.463×) | 41.385591 (1.408×) | 50.542843 (1.153×) | 56.913786 (1.024×) |
| aligned_16 | 58.170600 (1.000×) | 46.472753 (1.252×) | 40.167291 (1.448×) | 41.603342 (1.398×) | 50.804060 (1.145×) | 57.046523 (1.020×) |
| wide_128 | 48.224063 (1.000×) | 39.264642 (1.228×) | 35.433748 (1.361×) | 38.996640 (1.237×) | 49.162674 (0.981×) | 60.157055 (0.802×) |
| wide_256 | 43.250732 (1.000×) | 33.101659 (1.307×) | 30.479988 (1.419×) | 36.370627 (1.189×) | 49.533005 (0.873×) | 61.792559 (0.700×) |

### Supplied uniform generators: default sizes and larger scaling size

| Case | 1 CPU | 4 CPUs | 8 CPUs | 16 CPUs | 32 CPUs | 64 CPUs |
|---|---:|---:|---:|---:|---:|---:|
| uniform_one_hole_n256 | 0.005092 (1.000×) | 0.005234 (0.973×) | 0.005152 (0.988×) | 0.005075 (1.003×) | 0.005223 (0.975×) | 0.005280 (0.964×) |
| uniform_occupied_tail_n256 | 0.014525 (1.000×) | 0.014404 (1.008×) | 0.014198 (1.023×) | 0.013989 (1.038×) | 0.014444 (1.006×) | 0.014381 (1.010×) |
| uniform_last_hole_n256 | 0.025461 (1.000×) | 0.025388 (1.003×) | 0.025145 (1.013×) | 0.025397 (1.002×) | 0.025283 (1.007×) | 0.025072 (1.015×) |
| uniform_no_fit_n256 | 0.042770 (1.000×) | 0.117728 (0.363×) | 0.103700 (0.412×) | 0.116861 (0.366×) | 0.174175 (0.246×) | 0.412963 (0.104×) |
| uniform_one_hole_n512 | 0.008726 (1.000×) | 0.008569 (1.018×) | 0.008513 (1.025×) | 0.008429 (1.035×) | 0.008564 (1.019×) | 0.008487 (1.028×) |
| uniform_occupied_tail_n512 | 0.027240 (1.000×) | 0.071227 (0.382×) | 0.064929 (0.420×) | 0.082873 (0.329×) | 0.119391 (0.228×) | 0.157529 (0.173×) |
| uniform_last_hole_n512 | 0.049396 (1.000×) | 0.084463 (0.585×) | 0.094919 (0.520×) | 0.119088 (0.415×) | 0.133974 (0.369×) | 0.170133 (0.290×) |
| uniform_no_fit_n512 | 0.073759 (1.000×) | 0.161152 (0.458×) | 0.167017 (0.442×) | 0.178959 (0.412×) | 0.227092 (0.325×) | 0.510780 (0.144×) |
| uniform_one_hole_n1024 | 0.015034 (1.000×) | 0.014925 (1.007×) | 0.014957 (1.005×) | 0.015164 (0.991×) | 0.015149 (0.992×) | 0.014762 (1.018×) |
| uniform_occupied_tail_n1024 | 0.051805 (1.000×) | 0.107202 (0.483×) | 0.098405 (0.526×) | 0.128503 (0.403×) | 0.196200 (0.264×) | 0.259478 (0.200×) |
| uniform_last_hole_n1024 | 0.093112 (1.000×) | 0.172689 (0.539×) | 0.195019 (0.477×) | 0.232267 (0.401×) | 0.292672 (0.318×) | 0.363538 (0.256×) |
| uniform_no_fit_n1024 | 0.129923 (1.000×) | 0.221962 (0.585×) | 0.264209 (0.492×) | 0.335360 (0.387×) | 0.343432 (0.378×) | 0.652190 (0.199×) |
| uniform_one_hole_n262144 | 4.596867 (1.000×) | 2.029198 (2.265×) | 1.497093 (3.071×) | 1.553193 (2.960×) | 2.546970 (1.805×) | 3.194668 (1.439×) |
| uniform_occupied_tail_n262144 | 19.417833 (1.000×) | 9.285816 (2.091×) | 7.353734 (2.641×) | 6.758248 (2.873×) | 10.111238 (1.920×) | 11.307220 (1.717×) |
| uniform_last_hole_n262144 | 36.615615 (1.000×) | 17.069055 (2.145×) | 13.688064 (2.675×) | 12.597355 (2.907×) | 18.667039 (1.962×) | 18.929669 (1.934×) |
| uniform_no_fit_n262144 | 58.472862 (1.000×) | 39.232237 (1.490×) | 36.095627 (1.620×) | 39.282192 (1.489×) | 49.027744 (1.193×) | 49.901297 (1.172×) |

## Files and reproduction

- `all_samples.csv`: all individual trial values, loop counts, validation counts/bytes and hashes.
- `summary.csv`: medians, quartiles, range, self-speedups and placement statistics for every case/algorithm/CPU count.
- `sharded_times_ms.csv`, `sharded_self_speedups.csv`, `parallel_times_ms.csv`, `parallel_self_speedups.csv`: wide tables.
- `placements.csv`: placed request and byte counts for both policies and serial baselines.
- `geomean_speedups.csv`: geometric means of per-case self-speedups, for all 15 mixed cases and the five original class-path cases. These are ratio summaries, not timings of a combined workload.
- `medians_r*_p*.csv`, `samples_r*_p*.csv`: individual process results; `tests_p*.log`: test logs.
- `metadata.json`, `source_sha256.json`: machine configuration, run orders and source verification.
- `examples/benchmark_capture.rs` is a copy of the supplied scaling harness with per-trial recording and the uniform generators appended; no algorithm edits.

From the crate directory (the runner overwrites these result files):

```sh
cargo build --offline --release --locked --example benchmark_capture
cargo test --offline --locked --no-run
python3 scripts/run_server_benchmarks.py
python3 scripts/summarize_server_benchmarks.py
```
