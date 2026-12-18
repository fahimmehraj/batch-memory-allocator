mod workloads;

use batch_memory_allocator::{
    Interval,
    checker::check_maximal,
    prefix_scan,
    sequential::{
        first_fit_increasing, less_naive_allocator, naive_allocator, segment_tree_allocator,
    },
};
use criterion::{
    BenchmarkGroup, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main,
    measurement::WallTime,
};
use std::{cell::OnceCell, env, hint::black_box};

type Input = (Vec<usize>, Vec<Interval>);
type Allocator = fn(&[usize], &[Interval]) -> Vec<Interval>;
type Generator = fn(usize, usize) -> Input;

const BATCH_ALLOCATORS: [(&str, Allocator); 2] = [
    ("prefix_scan", prefix_scan::parallel),
    ("ffi", first_fit_increasing),
];

fn occupied_tail(n: usize, blocks: usize) -> Input {
    let (requests, mut memory) = workloads::one_hole(n);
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
    value
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)
        .expect("benchmark dimensions must be positive integers")
}

fn bench_case(
    group: &mut BenchmarkGroup<WallTime>,
    case: &str,
    n: usize,
    allocators: &[(&str, Allocator)],
    generate: impl Fn() -> Input,
) {
    group.throughput(Throughput::Elements(n as u64));

    // Generate and validate once, outside timing. Skip filtered-out cases.
    let input = OnceCell::new();
    for &(algorithm, allocate) in allocators {
        group.bench_function(BenchmarkId::new(algorithm, case), |b| {
            let (requests, memory) = input.get_or_init(|| {
                let (requests, memory) = generate();
                let layout = prefix_scan::parallel(&requests, &memory);
                check_maximal(&requests, &memory, &layout).unwrap();
                let ffi = first_fit_increasing(&requests, &memory);
                check_maximal(&requests, &memory, &ffi).unwrap();
                (requests, memory)
            });
            b.iter(|| allocate(black_box(requests.as_slice()), black_box(memory.as_slice())));
        });
    }
}

fn benchmark(c: &mut Criterion) {
    let sizes = env::var("ALLOC_SIZES").unwrap_or_else(|_| "256,512,1024".into());
    let sizes: Vec<_> = sizes.split(',').map(positive_integer).collect();
    let fixed_blocks = env::var("ALLOC_BLOCKS").ok().map(|v| positive_integer(&v));

    let workloads: [(&str, Generator); 4] = [
        ("one_hole", |n, _| workloads::one_hole(n)),
        ("occupied_tail", occupied_tail),
        ("last_hole", last_hole),
        ("no_fit", no_fit),
    ];
    let mut allocators: Vec<(&str, Allocator)> = vec![
        ("naive", naive_allocator),
        ("blocks", less_naive_allocator),
        ("tree", segment_tree_allocator),
    ];

    allocators.extend(BATCH_ALLOCATORS);
    for (workload, generate) in workloads {
        // Check a small instance even when the requested sizes are very large.
        let (requests, memory) = generate(7, 3);
        let expected = naive_allocator(&requests, &memory);
        assert_eq!(
            less_naive_allocator(&requests, &memory),
            expected,
            "{workload}"
        );
        assert_eq!(
            segment_tree_allocator(&requests, &memory),
            expected,
            "{workload}"
        );

        let mut group = c.benchmark_group(workload);
        for &n in &sizes {
            let blocks = fixed_blocks.unwrap_or(n);
            let dimensions = if workload == "one_hole" {
                format!("n{n}")
            } else {
                format!("n{n}_b{blocks}")
            };
            bench_case(&mut group, &dimensions, n, &allocators, || {
                generate(n, blocks)
            });
        }
        group.finish();
    }
}

fn heterogeneous(c: &mut Criterion) {
    let mut group = c.benchmark_group("heterogeneous");
    bench_case(&mut group, "irregular", 262144, &BATCH_ALLOCATORS, || {
        workloads::irregular(262144, 32768)
    });
    // The largest virtual pools need 64-bit addresses.
    if usize::BITS >= 64 {
        let n = 1_048_576;
        for (name, holes, range, percent) in workloads::VARIED {
            bench_case(&mut group, name, n, &BATCH_ALLOCATORS, || {
                workloads::varied(n, holes, range, percent)
            });
        }
    }
    group.finish();

    let mut group = c.benchmark_group("seeded");
    for (n, holes, len) in workloads::SEEDED {
        let case = format!("n{n}_h{holes}_l{len}");
        bench_case(&mut group, &case, n, &BATCH_ALLOCATORS, || {
            workloads::seeded(n, holes, len)
        });
    }
    group.finish();
}

fn scaling(c: &mut Criterion) {
    let mut group = c.benchmark_group("scaling");
    let mut allocators = BATCH_ALLOCATORS.to_vec();
    allocators.push(("tree", segment_tree_allocator));

    for &(name, generate) in workloads::SCALING_WORKLOADS {
        for n in workloads::SCALING_SIZES {
            let case = format!("{name}_n{n}");
            bench_case(&mut group, &case, n, &allocators, || generate(n));
        }
    }
    group.finish();
}

criterion_group!(benches, benchmark, heterogeneous, scaling);
criterion_main!(benches);
