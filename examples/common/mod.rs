pub type Interval = (usize, usize, bool);

pub const CASES: [(usize, usize, usize); 10] = [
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

pub fn seeded(n: usize, h: usize, len: usize) -> (Vec<usize>, Vec<Interval>) {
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
    (r, m)
}

/// Subtract the original occupied intervals, including the wider separators
/// in aligned_16. Trees and batch allocators may place different requests.
pub fn placed(before: &[Interval], after: &[Interval]) -> (usize, usize) {
    fn occupied(map: &[Interval]) -> (usize, usize) {
        let mut count = 0;
        let mut bytes = 0;
        for &(lo, hi, free) in map {
            if !free {
                count += 1;
                bytes += hi - lo;
            }
        }
        (count, bytes)
    }
    let (old_count, old_bytes) = occupied(before);
    let (count, bytes) = occupied(after);
    (count - old_count, bytes - old_bytes)
}
