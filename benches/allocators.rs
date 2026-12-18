use batch_memory_allocator::{
    batch::batch_allocator,
    parallel::parallel_allocator,
    sharded::sharded_allocator,
    sequential::{less_naive_allocator, naive_allocator, segment_tree_allocator},
};
use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use std::{cell::OnceCell, env, hint::black_box};

type Interval = (usize, usize, bool);
type Input = (Vec<usize>, Vec<Interval>);
type Allocator = fn(&[usize], &[Interval]) -> Vec<Interval>;
type Generator = fn(usize, usize) -> Input;

fn one_hole(n: usize, _: usize) -> Input {
    (vec![1; n], vec![(0, n, true)])
}

fn occupied_tail(n: usize, blocks: usize) -> Input {
    let (requests, mut memory) = one_hole(n, blocks);
    for i in 0..blocks {
        memory.push((n + i, n + i + 1, false));
    }
    (requests, memory)
}

// Each one-byte hole is followed by a one-byte occupied interval.
fn small_holes(count: usize) -> Vec<Interval> {
    let mut memory = Vec::new();
    for i in 0..count {
        let start = 2 * i;
        memory.push((start, start + 1, true));
        memory.push((start + 1, start + 2, false));
    }
    memory
}

fn last_hole(n: usize, holes: usize) -> Input {
    let mut memory = small_holes(holes - 1);
    let start = 2 * (holes - 1);
    memory.push((start, start + 2 * n, true));
    (vec![2; n], memory)
}

fn no_fit(n: usize, holes: usize) -> Input {
    (vec![2; n], small_holes(holes))
}

fn positive_integer(value: &str) -> usize {
    value.trim().parse::<usize>().ok().filter(|&n| n > 0)
        .expect("benchmark dimensions must be positive integers")
}

fn benchmark(c: &mut Criterion) {
    let sizes = env::var("ALLOC_SIZES").unwrap_or_else(|_| "256,512,1024".into());
    let sizes: Vec<_> = sizes.split(',').map(positive_integer).collect();
    let fixed_blocks = env::var("ALLOC_BLOCKS").ok().map(|v| positive_integer(&v));

    let workloads: [(&str, Generator); 4] = [
        ("one_hole", one_hole),
        ("occupied_tail", occupied_tail),
        ("last_hole", last_hole),
        ("no_fit", no_fit),
    ];
    let allocators: [(&str, Allocator); 6] = [
        ("naive", naive_allocator),
        ("blocks", less_naive_allocator),
        ("tree", segment_tree_allocator),
        ("batch", batch_allocator),
        ("parallel", parallel_allocator),
        ("sharded", sharded_allocator),
    ];

    for (workload, generate) in workloads {
        // Check a small instance even when the requested sizes are very large.
        let (requests, memory) = generate(7, 3);
        let expected = naive_allocator(&requests, &memory);
        assert_eq!(less_naive_allocator(&requests, &memory), expected, "{workload}");
        assert_eq!(segment_tree_allocator(&requests, &memory), expected, "{workload}");
        // The four uniform workloads admit the same layout for all policies.
        assert_eq!(batch_allocator(&requests, &memory), expected, "{workload}");
        assert_eq!(parallel_allocator(&requests, &memory), expected, "{workload}");
        assert_eq!(sharded_allocator(&requests, &memory), expected, "{workload}");

        let mut group = c.benchmark_group(workload);
        for &n in &sizes {
            let blocks = fixed_blocks.unwrap_or(n);
            let dimensions = if workload == "one_hole" {
                format!("n{n}")
            } else {
                format!("n{n}_b{blocks}")
            };
            group.throughput(Throughput::Elements(n as u64));

            // Share one input across algorithms. Filtered-out cases need no large input.
            let input = OnceCell::new();
            for (algorithm, allocate) in allocators {
                group.bench_function(BenchmarkId::new(algorithm, &dimensions), |b| {
                    let (requests, memory) = input.get_or_init(|| generate(n, blocks));
                    b.iter(|| {
                        allocate(black_box(requests.as_slice()), black_box(memory.as_slice()))
                    });
                });
            }
        }
        group.finish();
    }
}

criterion_group!(benches, benchmark);
criterion_main!(benches);
