//! End-to-end comparison for the same seeded batches as allocator_probe.rs.
//! Run with cargo run --release --example compare. Set RAYON_NUM_THREADS
//! before launching the process to compare different pool sizes.
use batch_memory_allocator::{
    batch::batch_allocator,
    parallel::{parallel_allocator, workers},
    sequential::segment_tree_allocator,
};
use std::{hint::black_box, time::Instant};

type Interval = (usize, usize, bool);
type Allocator = fn(&[usize], &[Interval]) -> Vec<Interval>;

fn placed(out: &[Interval], holes: usize) -> (usize, usize) {
    // Inputs below alternate free holes with occupied one-byte separators.
    let separators = holes - 1;
    let mut count = 0;
    let mut bytes = 0;
    for &(a, b, free) in out {
        if !free {
            count += 1;
            bytes += b - a;
        }
    }
    (count - separators, bytes - separators)
}

fn main() {
    let backend = if cfg!(feature = "rayon") {
        "rayon"
    } else {
        "scoped"
    };
    eprintln!(
        "backend={backend}, workers={}, median of 9 trials (ms per call)",
        workers()
    );
    let allocators: [Allocator; 3] = [segment_tree_allocator, batch_allocator, parallel_allocator];
    println!(
        "requests,holes,length,path,tree_ms,batch_ms,parallel_ms,vs_tree,vs_batch,tree_count,batch_count,tree_bytes,batch_bytes"
    );
    for (n, h, len) in [
        (1024, 16, 2239),
        (262144, 1, 8912959),
        (262144, 4096, 2239),
        (262144, 4096, 2122),
        (262144, 32768, 335),
        (262144, 32768, 305),
        (262144, 32768, 263),
        (262144, 131072, 62),
        (1048576, 16384, 2239),
        (1048576, 16384, 2122),
    ] {
        let mut state = 98372013u64;
        let r: Vec<usize> = (0..n)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (state >> 58) as usize + 1
            })
            .collect();
        let mut m = Vec::with_capacity(2 * h - 1);
        for i in 0..h {
            let p = i * (len + 1);
            m.push((p, p + len, true));
            if i + 1 < h {
                m.push((p + len, p + len + 1, false));
            }
        }
        let tree = placed(&segment_tree_allocator(&r, &m), h);
        let expected = batch_allocator(&r, &m);
        let batch = placed(&expected, h);
        assert_eq!(
            parallel_allocator(&r, &m),
            expected,
            "n={n} h={h} len={len}"
        );
        drop(expected);

        let mut times = [[0.0; 9]; 3];
        let loops = if n < 2000 { 100 } else { 1 };
        for trial in 0..9 {
            for k in 0..3 {
                let index = (trial + k) % 3;
                let f = allocators[index];
                let start = Instant::now();
                for _ in 0..loops {
                    black_box(f(black_box(&r), black_box(&m)));
                }
                times[index][trial] = start.elapsed().as_secs_f64() * 1e3 / loops as f64;
            }
        }
        let [a, b, p] = times.map(|mut t| {
            t.sort_by(f64::total_cmp);
            t[4]
        });
        let path = if r[..n - 1].iter().sum::<usize>()
            < h * len.saturating_sub(r.iter().max().unwrap() - 1)
        {
            "direct"
        } else {
            "classes"
        };
        println!(
            "{n},{h},{len},{path},{a:.5},{b:.5},{p:.5},{:.2},{:.2},{},{},{},{}",
            a / p,
            b / p,
            tree.0,
            batch.0,
            tree.1,
            batch.1
        );
    }
}
