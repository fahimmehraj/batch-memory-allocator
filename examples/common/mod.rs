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
