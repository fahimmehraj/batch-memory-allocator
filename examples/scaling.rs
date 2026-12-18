//! One worker count per process. Use scripts/scale.py to compute self-speedup.
mod common;
use batch_memory_allocator::{
    batch::batch_allocator,
    parallel::{parallel_allocator, workers},
    sequential::segment_tree_allocator,
};
use common::{Interval, placed};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    hint::black_box,
    time::Instant,
};

type Allocator = fn(&[usize], &[Interval]) -> Vec<Interval>;

fn bench(case: &str, sizes: &[usize], memory: &[Interval]) {
    // Check the full ordered layout outside the timer, even for partial fits.
    let expected = batch_allocator(sizes, memory);
    let actual = parallel_allocator(sizes, memory);
    assert!(
        actual == expected,
        "parallel layout differs from batch for {case}"
    );
    drop(expected);
    let mut hash = DefaultHasher::new();
    actual.hash(&mut hash);
    let (count, bytes) = placed(memory, &actual);
    drop(actual);

    // Measure parallel placement in isolation at every pool size. Collect
    // the two serial baselines once and alternate their order across trials.
    let measure = |allocate: Allocator| {
        let loops = if sizes.len() < 2000 { 200 } else { 1 };
        let start = Instant::now();
        for _ in 0..loops {
            black_box(allocate(black_box(sizes), black_box(memory)));
        }
        start.elapsed().as_secs_f64() * 1000.0 / loops as f64
    };
    let mut samples = [0.; 9];
    for time in &mut samples {
        *time = measure(parallel_allocator);
    }
    samples.sort_by(f64::total_cmp);
    let p = workers();
    println!(
        "{case},{p},{},parallel,{:.6},{:.6},{:.6},{count},{bytes},{:016x}",
        sizes.len(),
        samples[4],
        samples[2],
        samples[6],
        hash.finish()
    );

    if p == 1 {
        let (tree_count, tree_bytes) = placed(memory, &segment_tree_allocator(sizes, memory));
        let baselines: [(&str, Allocator, usize, usize); 2] = [
            ("batch", batch_allocator, count, bytes),
            ("tree", segment_tree_allocator, tree_count, tree_bytes),
        ];
        let mut times = [[0.; 9]; 2];
        for trial in 0..9 {
            for k in 0..2 {
                let i = (trial + k) % 2;
                times[i][trial] = measure(baselines[i].1);
            }
        }
        for ((name, _, count, bytes), mut t) in baselines.into_iter().zip(times) {
            t.sort_by(f64::total_cmp);
            println!(
                "{case},{p},{},{name},{:.6},{:.6},{:.6},{count},{bytes},",
                sizes.len(),
                t[4],
                t[2],
                t[6]
            );
        }
    }
}

fn main() {
    let scale = std::env::args().nth(1).map_or(4, |s| {
        s.parse::<usize>()
            .ok()
            .filter(|&n| n > 0)
            .expect("scale must be a positive integer")
    });
    let (warm, map) = common::seeded(262144, 32768, 263);
    let now = Instant::now();
    while now.elapsed().as_millis() < 200 {
        black_box(parallel_allocator(&warm, &map));
    }

    println!("case,workers,requests,algorithm,ms,q1_ms,q3_ms,count,bytes,hash");
    for (n, h, len) in common::CASES {
        let (sizes, memory) = common::seeded(n, h, len);
        bench(&format!("n{n}_h{h}_len{len}"), &sizes, &memory);
    }
    // The extra tight case scales requests and holes by the same factor.
    let n = 262144usize.checked_mul(scale).expect("scale too large");
    let h = 32768 * scale;
    let (sizes, memory) = common::seeded(n, h, 263);
    bench(&format!("tight_n{n}_h{h}_len263"), &sizes, &memory);

    // Irregular capacities, then the same map with increasingly heavy loads.
    let (mut sizes, mut memory) = common::seeded(262144, 32768, 263);
    let mut cursor = 0;
    for (i, slot) in memory.iter_mut().enumerate() {
        let len = if slot.2 { 8 + ((i / 2) * 137 % 511) } else { 1 };
        *slot = (cursor, cursor + len, slot.2);
        cursor += len;
    }
    bench("irregular", &sizes, &memory);
    // Preserve the packing problem while using 16-byte units to exercise
    // exact keys above 128. Both sizes and addresses are scaled.
    let aligned: Vec<_> = sizes.iter().map(|s| s * 16).collect();
    let scaled: Vec<_> = memory
        .iter()
        .map(|&(a, b, f)| (a * 16, b * 16, f))
        .collect();
    bench("aligned_16", &aligned, &scaled);
    for (i, size) in sizes.iter_mut().enumerate() {
        *size += (i % 2) * 64;
    }
    bench("wide_128", &sizes, &memory);
    for (i, size) in sizes.iter_mut().enumerate() {
        *size += (i / 2 % 2) * 128;
    }
    bench("wide_256", &sizes, &memory);
}
