# batch-memory-allocator

hole = free region of memory

## Benchmarking

We used only `one_hole`, `fragmented` and `irregular` for the final benchmarks.
We tried the other workloads but left them out of the final comparison for simplicity.

- `one_hole` consists of one big hole of size n at the end to be filled by n one-byte requests
- `occupied_tail` is the same as one_hole, but now this big hole is at the front of the memory instead of at the end
- `last_hole` consists of holes of size 1, except for the last which is 2*n. Every request is for 2 bytes so only the last hole can accommodate them
- `no_fit` is like the scenario of last_hole but there is no big hole at the end so allocation is not possible
- `seeded` uses equal-sized holes and random requests of 1 to 64 bytes
- `heterogeneous` varies hole and request sizes, including fragmented pools, overloaded pools and requests with distinct sizes
- `scaling` runs `one_hole`, `irregular` and `fragmented` with 512, 10,000, 262,144 and 1,048,576 requests

### Run scenarios with `cargo bench --bench allocators`

## Testing

`cargo test`

See [`src/sequential.rs`](src/sequential.rs) for the three main sequential implementations used as a baseline.