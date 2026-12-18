//! Independent, deliberately literal model of the two passes for small inputs.
use batch_memory_allocator::{
    Interval, checker::check_maximal, prefix_scan, sequential::first_fit_increasing,
};
use rayon::ThreadPoolBuilder;

fn reference(s: &[usize], m: &[Interval], ffi_only: bool) -> Vec<Interval> {
    let mut groups = vec![vec![]; m.len()];
    let mut capacity: Vec<_> = m
        .iter()
        .map(|&(a, b, f)| if f { b - a } else { 0 })
        .collect();
    let mut end = 0u128;
    let cuts: Vec<_> = capacity
        .iter()
        .map(|&c| {
            end += c as u128;
            end
        })
        .collect();
    let mut x = 0u128;
    let mut pending = vec![];
    for &size in s {
        let i = cuts.partition_point(|&k| k <= x);
        x += size as u128;
        if !ffi_only && i < m.len() && x <= cuts[i] {
            groups[i].push(size);
            capacity[i] -= size;
        } else {
            pending.push(size);
        }
    }
    pending.sort_unstable();
    for size in pending {
        if let Some(i) = capacity.iter().position(|&v| v >= size) {
            capacity[i] -= size;
            groups[i].push(size);
        } else {
            break;
        }
    }
    let mut out = vec![];
    for (&(mut a, b, f), g) in m.iter().zip(groups) {
        for size in g {
            out.push((a, a + size, false));
            a += size;
        }
        if a < b {
            out.push((a, b, f));
        }
    }
    out
}

fn check(s: &[usize], m: &[Interval]) {
    let r = reference(s, m, false);
    assert_eq!(prefix_scan::parallel(s, m), r);
    check_maximal(s, m, &r).unwrap();
    let ffi = first_fit_increasing(s, m);
    assert_eq!(ffi, reference(s, m, true));
    check_maximal(s, m, &ffi).unwrap();
}

#[test]
fn example_and_boundaries() {
    let m = [(0, 8, true), (8, 10, false), (10, 19, true)];
    assert_eq!(
        prefix_scan::parallel(&[6, 4, 5], &m),
        vec![
            (0, 6, false),
            (6, 8, true),
            (8, 10, false),
            (10, 15, false),
            (15, 19, false)
        ]
    );
    assert_eq!(
        first_fit_increasing(&[6, 4, 5], &m),
        vec![
            (0, 4, false),
            (4, 8, true),
            (8, 10, false),
            (10, 15, false),
            (15, 19, true)
        ]
    );
    check(&[6, 4, 5], &m);
    check(&[8, 9], &m);
    // Exercise both sides of the independent FFI histogram cutoff.
    check(&[256, 1, 256], &[(0, 257, true), (300, 556, true)]);
    check(&[257, 1, 256], &[(0, 257, true), (300, 556, true)]);
    check(&[20, 2, 3, 8], &m);
    // The 9 spans three holes. Every later request starts beyond capacity,
    // but repair can still place all three in increasing order.
    check(&[9, 4, 3, 2], &[(0, 2, true), (3, 6, true), (7, 11, true)]);
    check(&[], &[]);
    check(&[1], &[]);
    check(&[], &m);
    check(&[1, 2], &[(4, 5, false)]);
    check(&[3], &[(0, 2, true), (2, 4, true)]);
    check(
        &[1, 50, 4, 1],
        &[(1, 4, true), (100, 110, true), (140, 150, true)],
    );
    let max = usize::MAX;
    check(&[max, 1, 3], &[(0, max, true)]);
    check(&[1, max, 2, 3], &[(0, 4, true), (4, max, true)]);
    check(&[max - 2, 10, 1], &[(0, max, true)]);
    check(&[max; 513], &[(0, max, true)]);
    check(
        &vec![max; 1200],
        &(0..600).map(|i| (i, i + 1, true)).collect::<Vec<_>>(),
    );
    check(
        &[1, 2, 3, 4, 1, 2],
        &(0..2048)
            .map(|i| (i, i + 1, i % 512 == 0))
            .collect::<Vec<_>>(),
    );
    check(&[1; 8193], &[(0, 8192, true)]);
}

#[test]
fn random_maps() {
    let pool = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    pool.install(|| {
        let mut state = 0x827927u64;
        let mut rng = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as usize
        };
        for t in 0..1500 {
            let width = [1, 7, 64, 1024, 42_531][t % 5];
            let requests: Vec<_> = (0..(rng() % 1600)).map(|_| 1 + rng() % width).collect();
            let mut x = 0;
            let m: Vec<_> = (0..rng() % 900)
                .map(|_| {
                    let a = x;
                    x += 1 + rng() % (width * (1 + t % 11));
                    let v = (a, x, rng() % 4 != 0);
                    x += rng() % 5;
                    v
                })
                .collect();
            check(&requests, &m);
        }
    });
}

#[test]
fn parallel_boundaries() {
    let s: Vec<_> = (0..90001).map(|i| 1 + i * 37 % 2009).collect();
    let m: Vec<_> = (0..25000)
        .map(|i| (i * 10000, i * 10000 + 1 + i * 157 % 9999, i % 4 != 0))
        .collect();
    let expected = reference(&s, &m, false);
    check_maximal(&s, &m, &expected).unwrap();
    for k in [1, 2, 3, 4, 8] {
        let pool = ThreadPoolBuilder::new().num_threads(k).build().unwrap();
        assert!(pool.install(|| prefix_scan::parallel(&s, &m)) == expected);
    }
}

#[test]
fn maximal_can_leave_requests_unplaced() {
    let memory = [(0, 6, true), (7, 11, true)];
    let sizes = [4, 3, 3];
    // Prefix placement keeps 4 and the last 3, leaving tails of 2 and 1.
    let layout = prefix_scan::parallel(&sizes, &memory);
    assert_eq!(check_maximal(&sizes, &memory, &layout), Ok((2, 7)));

    let ffi = first_fit_increasing(&sizes, &memory);
    assert_eq!(check_maximal(&sizes, &memory, &ffi), Ok((3, 10)));
}

#[test]
fn checker_rejects_invalid_layouts() {
    let hole = [(0, 6, true)];
    // A skipped request still fits, including an exact fit.
    assert!(check_maximal(&[4, 2], &hole, &[(0, 4, false), (4, 6, true)]).is_err());
    // One request cannot be used twice.
    assert!(check_maximal(&[3], &hole, &[(0, 3, false), (3, 6, false)]).is_err());
    // Allocations must be packed against the left edge.
    assert!(check_maximal(&[3], &hole, &[(0, 3, true), (3, 6, false)]).is_err());
    // Adjacent holes remain separate, and occupied intervals cannot change.
    assert!(check_maximal(&[6], &[(0, 3, true), (3, 6, true)], &[(0, 6, false)]).is_err());
    assert!(check_maximal(&[], &[(0, 6, false)], &hole).is_err());
}
