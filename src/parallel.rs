//! Parallel batch placement. Each input interval is a separate region.
//! Output order and the choice of holes are independent of worker count.
mod blocks;
mod classes;

pub use blocks::workers;
use blocks::{chunk_size, chunks, generate};

type Interval = (usize, usize, bool);

const REQUEST_BLOCK: usize = 8192;
const OUTPUT_GRAIN: usize = 4096;

/// Pack requests using the same policy as [crate::batch::batch_allocator].
/// Sizes must be positive. Memory must be sorted, disjoint and nonempty
/// per interval. Blocks that cannot be placed are skipped.
pub fn parallel_allocator(sizes: &[usize], memory: &[Interval]) -> Vec<Interval> {
    if sizes.is_empty() {
        return memory.to_vec();
    }

    let requests = Requests::summarize(sizes);
    let width = chunk_size(memory.len(), 1024);
    let mut budgets = vec![(0usize, 0usize); memory.len().div_ceil(width)];
    // Each memory block needs only its total safe starts and largest free
    // interval. Do not build a full limits array just to discard it on fallback.
    let grain = chunk_size(budgets.len(), (32768 / width).max(1));
    chunks(&mut budgets, grain, |b, group| {
        let intervals = memory[b * grain * width..].chunks(width);
        for (budget, block) in group.iter_mut().zip(intervals) {
            for &(lo, hi, free) in block {
                if free {
                    let len = hi - lo;
                    budget.0 += len.saturating_sub(requests.largest - 1);
                    budget.1 = budget.1.max(len);
                }
            }
        }
    });
    let mut capacity = 0;
    let mut largest_hole = 0;
    for (safe, largest) in &mut budgets {
        let count = *safe;
        *safe = capacity;
        capacity += count;
        largest_hole = largest_hole.max(*largest);
    }
    if requests.smallest > largest_hole {
        return generate(
            memory.len(),
            chunk_size(memory.len(), OUTPUT_GRAIN),
            |start, out| {
                for &interval in &memory[start..start + out.len()] {
                    out.write(interval);
                }
            },
        );
    }
    if requests.last_start >= capacity {
        return classes::allocate(sizes, memory);
    }
    if memory.len() == 1 {
        return requests.single_hole(memory[0]);
    }
    requests.direct(memory, width, budgets)
}

// The first field of each checkpoint becomes the starting byte offset of
// its block. Only the final request's start is needed to test capacity.
struct Requests<'a> {
    sizes: &'a [usize],
    checkpoints: Vec<(usize, usize, usize)>,
    last_start: usize,
    largest: usize,
    smallest: usize,
}

impl<'a> Requests<'a> {
    fn summarize(sizes: &'a [usize]) -> Self {
        let (&last, earlier) = sizes.split_last().unwrap();
        assert!(last > 0);
        let mut checkpoints = vec![(0, last, last); sizes.len().div_ceil(REQUEST_BLOCK)];
        let grain = chunk_size(checkpoints.len(), 2);
        chunks(&mut checkpoints, grain, |b, group| {
            let start = b * grain * REQUEST_BLOCK;
            for (slot, block) in group.iter_mut().zip(earlier[start..].chunks(REQUEST_BLOCK)) {
                let (mut sum, mut max, mut min) = (0usize, last, last);
                for &size in block {
                    assert!(size > 0);
                    max = max.max(size);
                    min = min.min(size);
                    sum = sum.saturating_add(size);
                }
                *slot = (sum, max, min);
            }
        });
        let (mut last_start, mut largest, mut smallest) = (0usize, last, last);
        for (sum, max, min) in &mut checkpoints {
            let bytes = *sum;
            *sum = last_start;
            // A saturated start cannot pass the capacity guard.
            last_start = last_start.saturating_add(bytes);
            largest = largest.max(*max);
            smallest = smallest.min(*min);
        }
        Self {
            sizes,
            checkpoints,
            last_start,
            largest,
            smallest,
        }
    }

    fn single_hole(&self, (lo, hi, _): Interval) -> Vec<Interval> {
        let n = self.sizes.len();
        let tail = lo + self.last_start + self.sizes[n - 1];
        let width = chunk_size(self.checkpoints.len(), 2) * REQUEST_BLOCK;
        generate(n + usize::from(tail < hi), width, |start, out| {
            let end = n.min(start + out.len());
            if start < end {
                let addr = lo + self.checkpoints[start / REQUEST_BLOCK].0;
                out.pack(addr, &self.sizes[start..end]);
            }
            if out.len() > 0 {
                out.write((tail, hi, true));
            }
        })
    }

    // Jump over whole request blocks in a sparse merge. A request that
    // starts exactly at a limit belongs to the following hole.
    fn advance(&self, rank: &mut usize, pos: &mut usize, limit: usize) {
        if *pos >= limit || *rank == self.sizes.len() {
            return;
        }
        let next = *rank / REQUEST_BLOCK + 1;
        if next < self.checkpoints.len() && self.checkpoints[next].0 <= limit {
            let block = self.checkpoints.partition_point(|s| s.0 <= limit) - 1;
            *rank = block * REQUEST_BLOCK;
            *pos = self.checkpoints[block].0;
        }
        while *rank < self.sizes.len() && *pos < limit {
            *pos += self.sizes[*rank];
            *rank += 1;
        }
    }

    fn prefix(&self, rank: usize) -> usize {
        let block = (rank / REQUEST_BLOCK).min(self.checkpoints.len() - 1);
        self.checkpoints[block].0
            + self.sizes[block * REQUEST_BLOCK..rank]
                .iter()
                .sum::<usize>()
    }

    fn direct(
        &self,
        memory: &[Interval],
        width: usize,
        mut blocks: Vec<(usize, usize)>,
    ) -> Vec<Interval> {
        // In one pass, record the end request rank and cumulative local
        // output count of each interval, including any free tail.
        let mut ends = vec![(0usize, 0usize); memory.len()];
        let mut parts = ends.chunks_mut(width).zip(&mut blocks).collect::<Vec<_>>();
        chunks(&mut parts, 1, |b, part| {
            let (dst, summary) = &mut part[0];
            let mut limit = summary.0;
            let (mut rank, mut pos, mut count) = (0, 0, 0);
            self.advance(&mut rank, &mut pos, limit);
            for (slot, &(lo, hi, free)) in dst.iter_mut().zip(&memory[b * width..]) {
                let (first, prev) = (rank, pos);
                if free {
                    limit += (hi - lo).saturating_sub(self.largest - 1);
                    self.advance(&mut rank, &mut pos, limit);
                }
                count += rank - first + usize::from(pos - prev < hi - lo);
                *slot = (rank, count);
            }
            summary.1 = count;
        });

        // Reuse the block summaries for global output ranges. Splitting by
        // output rank lets several workers fill even a single large hole.
        let mut n = 0;
        for block in &mut blocks {
            let start = n;
            n += block.1;
            *block = (start, n);
        }
        generate(n, chunk_size(n, OUTPUT_GRAIN), |start, out| {
            let stop = start + out.len();
            let mut block = blocks.partition_point(|&(_, end)| end <= start);
            let base = block * width;
            let mut i = base
                + ends[base..ends.len().min(base + width)]
                    .partition_point(|&(_, local)| local <= start - blocks[block].0);
            let mut prev = blocks[block].0 + if i == base { 0 } else { ends[i - 1].1 };
            let mut first = if i == 0 { 0 } else { ends[i - 1].0 };
            let mut rank = start;
            while rank < stop {
                if i == (block + 1) * width {
                    block += 1;
                }
                let (lo, hi, free) = memory[i];
                let (end, local) = ends[i];
                let next = blocks[block].0 + local;
                let count = stop.min(next) - rank;
                let from = first + (rank - prev);
                let upto = (from + count).min(end);
                // Only a chunk starting inside a hole needs to recover a
                // partial prefix. All following holes start at their left edge.
                let mut cursor = lo;
                if from > first {
                    cursor += self.prefix(from) - self.prefix(first);
                }
                cursor = out.pack(cursor, &self.sizes[from..upto]);
                if upto - from < count {
                    out.write((cursor, hi, free));
                }
                i += 1;
                first = end;
                rank += count;
                prev = next;
            }
        })
    }
}

// Merge increasing request starts with hole limits. A start exactly at a
// boundary belongs to the next hole. Jump across long runs in a sparse merge.
fn boundaries(prefix: &[usize], limits: &[usize]) -> Vec<usize> {
    let starts = &prefix[..prefix.len() - 1];
    let mut ranks = vec![0; limits.len()];
    let width = chunk_size(limits.len(), 4096);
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
    fn direct_checkpoint_boundaries() {
        // One hole ends exactly at a checkpoint, then a separator and a
        // second large hole. The last request may start a block of its own.
        let boundary = 2 * REQUEST_BLOCK;
        for n in [boundary - 1, boundary, boundary + 1] {
            let sizes = vec![1; n];
            check(&sizes, &[(37, 37 + n + 1, true)]);
            check(
                &sizes,
                &[
                    (0, REQUEST_BLOCK, true),
                    (REQUEST_BLOCK, REQUEST_BLOCK + 1, false),
                    (REQUEST_BLOCK + 1, n + 2, true),
                ],
            );
        }
    }

    #[test]
    fn no_fit_preserves_occupied_and_free_intervals() {
        let memory: Vec<_> = (0..2 * OUTPUT_GRAIN + 1)
            .map(|i| (i * 7, i * 7 + 1 + i % 4, i % 4 != 3))
            .collect();
        check(&[4, 8, 5], &memory);
        // A single smaller request must prevent the no-fit shortcut.
        check(&[4, 8, 3], &memory);
    }

    #[test]
    fn class_ranges_cross_output_chunks() {
        // The oversized request forces fallback. The other three classes
        // all contribute long runs to the same hole, followed by a tail.
        let n = 2 * OUTPUT_GRAIN + 5;
        let mut sizes = vec![usize::MAX];
        for _ in 0..n {
            sizes.extend([3, 7, 1]);
        }
        check(&sizes, &[(7, 7 + 11 * n + 2, true)]);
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
