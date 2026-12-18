//! One worker count per process. Run via scripts/scale.py for speedup ratios.
mod common;
use batch_memory_allocator::{
    batch::batch_allocator,
    checker::check_maximal,
    parallel::{parallel_allocator, workers},
    sequential::segment_tree_allocator,
    sharded::sharded_allocator,
};
use common::Interval;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    hint::black_box,
    time::Instant,
};

type Allocator = fn(&[usize], &[Interval]) -> Vec<Interval>;

fn bench(case: &str, sizes: &[usize], memory: &[Interval]) {
    let allocators: [(&str, Allocator); 4] = [
        ("parallel", parallel_allocator),
        ("sharded", sharded_allocator),
        ("batch", batch_allocator),
        ("tree", segment_tree_allocator),
    ];
    // Time the same pair in every process. Measure serial baselines separately
    // in the one-worker process so they stay fixed across a strong-scaling run.
    for pair in allocators
        .chunks(2)
        .take(if workers() == 1 { 2 } else { 1 })
    {
        let stats = pair
            .iter()
            .map(|(_, f)| {
                let out = f(sizes, memory);
                let (count, bytes) = check_maximal(sizes, memory, &out).unwrap();
                let mut hash = DefaultHasher::new();
                out.hash(&mut hash);
                (count, bytes, hash.finish())
            })
            .collect::<Vec<_>>();
        let loops = if sizes.len() < 2000 { 200 } else { 1 };
        let mut times = [[0.; 2]; 9];
        for (trial, sample) in times.iter_mut().enumerate() {
            for k in 0..2 {
                let i = (trial + k) % 2;
                let f = pair[i].1;
                let start = Instant::now();
                for _ in 0..loops {
                    black_box(f(black_box(sizes), black_box(memory)));
                }
                sample[i] = start.elapsed().as_secs_f64() * 1000. / loops as f64;
            }
        }
        for (i, (name, _)) in pair.iter().enumerate() {
            let mut samples = times.map(|pair| pair[i]);
            samples.sort_by(f64::total_cmp);
            let (count, bytes, hash) = stats[i];
            println!(
                "{case},{},{},{name},{:.6},{:.6},{:.6},{count},{bytes},{hash:016x}",
                workers(),
                sizes.len(),
                samples[4],
                samples[2],
                samples[6]
            );
        }
    }
}

fn main() {
    // Avoid charging process startup, pool initialization or a cold CPU to
    // the 1024-request case (which has only a single logical shard).
    let (warm, map) = common::seeded(262144, 32768, 263);
    let now = Instant::now();
    while now.elapsed().as_millis() < 200 {
        black_box(sharded_allocator(&warm, &map));
        black_box(parallel_allocator(&warm, &map));
    }
    println!("case,workers,requests,algorithm,ms,q1_ms,q3_ms,count,bytes,hash");
    for (n, h, len) in common::CASES {
        let (sizes, memory) = common::seeded(n, h, len);
        bench(&format!("n{n}_h{h}_len{len}"), &sizes, &memory);
    }
    // Extend the tight case for larger machines. The seed and load stay fixed.
    let scale: usize = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "4".into())
        .parse()
        .unwrap();
    let (n, h) = (262144 * scale, 32768 * scale);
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
