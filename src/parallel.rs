//! Parallel batch placement. Each input interval is a separate region.
//! Output order and the choice of holes are independent of worker count.
mod blocks;
mod classes;

pub use blocks::workers;
use blocks::{chunk_size, chunks, generate, scan};

type Interval = (usize, usize, bool);

/// Pack requests using the same policy as [crate::batch::batch_allocator].
/// Sizes must be positive. Memory must be sorted, disjoint and nonempty
/// per interval. Blocks that cannot be placed are skipped.
pub fn parallel_allocator(sizes: &[usize], memory: &[Interval]) -> Vec<Interval> {
    if sizes.is_empty() {
        return memory.to_vec();
    }
    // Sum only up to the final start. Even if the whole request batch
    // would overflow usize, a saturated start can never pass the guard.
    let (&last, earlier) = sizes.split_last().unwrap();
    assert!(last > 0);
    let width = chunk_size(sizes.len(), 8192);
    let mut sums = vec![(0usize, 0usize); sizes.len().div_ceil(width)];
    chunks(&mut sums, 1, |b, summary| {
        let start = b * width;
        let mut largest = last;
        let mut sum = 0usize;
        for &s in &earlier[start..earlier.len().min(start + width)] {
            assert!(s > 0);
            largest = largest.max(s);
            sum = sum.saturating_add(s);
        }
        summary[0] = (sum, largest);
    });
    let largest = sums.iter().map(|s| s.1).max().unwrap();
    let mut total = 0usize;
    for (sum, _) in &mut sums {
        let old = *sum;
        *sum = total;
        total = total.saturating_add(old);
    }

    // The first H - largest + 1 starts in a hole of length H are safe.
    // Use virtual positions to choose holes, then pack tightly from the left.
    let limits = scan(memory.len(), |i| {
        let (lo, hi, free) = memory[i];
        if free {
            (hi - lo).saturating_sub(largest - 1)
        } else {
            0
        }
    });
    let capacity = limits[memory.len()];
    if total >= capacity {
        return classes::allocate(sizes, memory);
    }

    let mut prefix = vec![0; sizes.len() + 1];
    chunks(&mut prefix[..sizes.len()], width, |b, block| {
        let mut pos = sums[b].0;
        for (dst, &s) in block.iter_mut().zip(&sizes[b * width..]) {
            *dst = pos;
            pos += s;
        }
    });
    prefix[sizes.len()] = total + last;
    let ranks = boundaries(&prefix, &limits);
    // Each interval emits its assigned requests and, if nonempty, a tail.
    let ends = scan(memory.len(), |i| {
        let (a, b, _) = memory[i];
        let (first, end) = (ranks[i], ranks[i + 1]);
        end - first + usize::from(prefix[end] - prefix[first] < b - a)
    });
    render(&ends, |i, k| {
        let (a, b, free) = memory[i];
        let first = ranks[i];
        let rank = first + k;
        let addr = a + (prefix[rank] - prefix[first]);
        if rank == ranks[i + 1] {
            (addr, b, free)
        } else {
            (addr, addr + sizes[rank], false)
        }
    })
}

// Merge increasing request starts with hole limits. A start exactly at a
// boundary belongs to the next hole. Jump across long runs in a sparse merge.
fn boundaries(prefix: &[usize], limits: &[usize]) -> Vec<usize> {
    let starts = &prefix[..prefix.len() - 1];
    let mut ranks = vec![0; limits.len()];
    let width = chunk_size(limits.len(), 512);
    chunks(&mut ranks, width, |b, block| {
        let mut j = starts.partition_point(|&s| s < limits[b * width]);
        for (slot, &limit) in block.iter_mut().zip(&limits[b * width..]) {
            if j + 16 < starts.len() && starts[j + 16] < limit {
                // Exponential search bounds the work by the distance advanced.
                let mut step = 32;
                while step < starts.len() - j && starts[j + step] < limit {
                    step *= 2;
                }
                j += starts[j..starts.len().min(j + step)].partition_point(|&s| s < limit);
            } else {
                while j < starts.len() && starts[j] < limit {
                    j += 1;
                }
            }
            *slot = j;
        }
    });
    ranks
}

// Partition by output rank, not by holes. Even a single large hole can
// be materialized concurrently. Each worker locates its first interval once.
fn render(ends: &[usize], piece: impl Fn(usize, usize) -> Interval + Sync) -> Vec<Interval> {
    let piece = &piece;
    generate(*ends.last().unwrap(), |start| {
        let mut i = ends.partition_point(|&e| e <= start) - 1;
        (start..).map(move |rank| {
            while rank >= ends[i + 1] {
                i += 1;
            }
            piece(i, rank - ends[i])
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::batch_allocator;
    use std::collections::BTreeMap;

    // Check independently of both placement algorithms. Each free region
    // must be a sequence of requested blocks followed by at most one tail.
    fn check(sizes: &[usize], memory: &[Interval]) {
        let out = parallel_allocator(sizes, memory);
        assert_eq!(out, batch_allocator(sizes, memory));
        let mut remaining = BTreeMap::new();
        for &size in sizes {
            *remaining.entry(size).or_insert(0usize) += 1;
        }
        let mut pieces = out.into_iter();
        let mut largest = 0;
        for &(lo, hi, free) in memory {
            if !free {
                assert_eq!(pieces.next(), Some((lo, hi, false)));
                continue;
            }
            let mut cursor = lo;
            while cursor < hi {
                let (a, b, unused) = pieces.next().unwrap();
                assert_eq!(a, cursor);
                assert!(a < b && b <= hi);
                if unused {
                    assert_eq!(b, hi);
                    largest = largest.max(b - a);
                } else {
                    let count = remaining.get_mut(&(b - a)).unwrap();
                    assert!(*count > 0);
                    *count -= 1;
                }
                cursor = b;
            }
        }
        assert!(pieces.next().is_none());
        assert!(remaining.into_iter().all(|(s, k)| k == 0 || s > largest));
    }

    #[test]
    fn endpoints_and_large_addresses() {
        check(&[], &[]);
        check(&[1], &[]);
        check(&[2, 3], &[(0, 1, false), (2, 3, true)]);
        check(
            &[8, 3, 6, 4],
            &[(0, 16, true), (16, 20, false), (24, 40, true)],
        );
        check(&[8, 6, 6], &[(0, 12, true), (14, 20, true)]);
        check(&[5, 6, 8], &[(0, 5, true), (6, 13, true), (14, 21, true)]);
        check(&[usize::MAX], &[(0, usize::MAX, true)]);
        check(&[usize::MAX, 1], &[(0, usize::MAX, true)]);
        check(&[usize::MAX - 1, 2, 1], &[(0, usize::MAX, true)]);
    }

    #[test]
    fn fragmented_batches() {
        let mut state = 17u64;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as usize
        };
        for n in (1..90).chain([8193, 32769, 90000]) {
            let sizes: Vec<_> = (0..n).map(|_| 1 + next() % 64).collect();
            let mut start = 0;
            let memory: Vec<_> = (0..n / 2 + 1)
                .map(|_| {
                    let end = start + 1 + next() % 159;
                    let interval = (start, end, next() % 5 != 0);
                    start = end + 1;
                    interval
                })
                .collect();
            check(&sizes, &memory);
        }
    }

    #[test]
    fn parallel_output_and_matching() {
        let sizes: Vec<_> = (0..70001).map(|i| 33 + i % 32).collect();
        check(&sizes, &[(100, 5000000, true)]);
        check(&sizes, &[(100, 2000000, true)]);
        let small: Vec<_> = (0..35000)
            .map(|i| (i * 64, i * 64 + 33 + i % 31, true))
            .collect();
        check(&sizes, &small);
        let holes: Vec<_> = (0..20000).map(|i| (i * 512, i * 512 + 450, true)).collect();
        check(&sizes, &holes);
    }
}
