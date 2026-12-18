//! Deterministic batches for comparing prefix repair with First Fit Increasing.
use super::Input;

// (requests, holes, bytes per hole)
pub const SEEDED: [(usize, usize, usize); 10] = [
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
];

pub const SCALING_SIZES: [usize; 4] = [512, 10_000, 262_144, 1_048_576];

// (name, holes, maximum request size or 0 for distinct sizes, target capacity %)
const FRAGMENTED: (&str, usize, usize, usize) = ("fragmented", 262144, 1_000_000, 110);
pub const VARIED: [(&str, usize, usize, usize); 6] = [
    ("unique", 16384, 0, 110),
    ("wide", 65536, 1_000_000, 110),
    ("narrow", 65536, 64, 110),
    FRAGMENTED,
    ("overload", 65536, 1_000_000, 70),
    ("many_holes", 524288, 64, 100),
];

// Keep the original request-to-hole ratios as the batch grows.
type ScalingGenerator = fn(usize) -> Input;
pub const SCALING_WORKLOADS: &[(&str, ScalingGenerator)] = &[
    ("one_hole", one_hole),
    ("irregular", |n| irregular(n, n / 8)),
    #[cfg(target_pointer_width = "64")]
    ("fragmented", fragmented),
];

pub fn one_hole(n: usize) -> Input {
    (vec![1; n], vec![(0, n, true)])
}

#[cfg(target_pointer_width = "64")]
fn fragmented(n: usize) -> Input {
    let (_, _, range, percent) = FRAGMENTED;
    varied(n, n / 4, range, percent)
}

fn advance(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state
}

pub fn seeded(n: usize, holes: usize, len: usize) -> Input {
    let mut state = 98372013;
    let requests = (0..n)
        .map(|_| (advance(&mut state) >> 58) as usize + 1)
        .collect();
    let mut memory = Vec::with_capacity(2 * holes - 1);
    for i in 0..holes {
        let start = i * (len + 1);
        memory.push((start, start + len, true));
        if i + 1 < holes {
            memory.push((start + len, start + len + 1, false));
        }
    }
    (requests, memory)
}

pub fn irregular(n: usize, holes: usize) -> Input {
    let (requests, mut memory) = seeded(n, holes, 263);
    let mut start = 0;
    for (i, interval) in memory.iter_mut().enumerate() {
        let len = if interval.2 {
            8 + (i / 2) * 137 % 511
        } else {
            1
        };
        *interval = (start, start + len, interval.2);
        start += len;
    }
    (requests, memory)
}

pub fn varied(n: usize, holes: usize, range: usize, percent: usize) -> Input {
    let mut seed = 115;
    let mut next = || (advance(&mut seed) >> 16) as usize;
    let requests = if range == 0 {
        let mut sizes: Vec<_> = (1..=n).collect();
        for i in (1..n).rev() {
            sizes.swap(i, next() % (i + 1));
        }
        sizes
    } else {
        (0..n).map(|_| 1 + next() % range).collect()
    };
    let mut start = 0;
    let mut memory = Vec::with_capacity(2 * holes);
    let avg = requests.iter().sum::<usize>() / holes * percent / 100;
    for _ in 0..holes {
        let len = avg / 2 + next() % avg;
        memory.push((start, start + len, true));
        memory.push((start + len, start + len + 1, false));
        start += len + 1;
    }
    (requests, memory)
}
