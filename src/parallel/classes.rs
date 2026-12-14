//! Fallback for tight or fragmented pools. A live hole belongs to exactly
//! one bucket, so workers can mutate holes in a round without any locks.
use super::blocks::{chunk_size, chunks, generate, scan};
use super::{Interval, boundaries, render};

const LEVELS: usize = usize::BITS as usize + 1;
fn level(n: usize) -> usize {
    (usize::BITS - (n - 1).leading_zeros()) as usize
}

#[derive(Default)]
struct Hole {
    index: usize,
    cursor: usize,
    end: usize,
    pieces: Vec<Interval>,
}

impl Hole {
    fn available(&self) -> usize {
        self.end - self.cursor
    }
    fn place(&mut self, size: usize) {
        debug_assert!(size <= self.available());
        self.pieces.push((self.cursor, self.cursor + size, false));
        self.cursor += size;
    }
}

// Partition independently within chunks, then concatenate in input order.
fn buckets(sizes: &[usize]) -> Vec<Vec<usize>> {
    let width = chunk_size(sizes.len(), 16384);
    let mut local = vec![vec![Vec::new(); LEVELS]; sizes.len().div_ceil(width)];
    chunks(&mut local, 1, |i, b| {
        let start = i * width;
        for &s in &sizes[start..sizes.len().min(start + width)] {
            b[0][level(s)].push(s);
        }
    });
    let mut result = vec![Vec::new(); LEVELS];
    let bin_width = chunk_size(LEVELS, 1);
    chunks(&mut result, bin_width, |i, bs| {
        let start = i * bin_width;
        for (k, bin) in bs.iter_mut().enumerate() {
            let n = local.iter().map(|v| v[start + k].len()).sum();
            bin.reserve_exact(n);
            for v in &local {
                bin.extend_from_slice(&v[start + k]);
            }
        }
    });
    result
}

fn one_each(holes: &mut [&mut Hole], requests: &[usize]) {
    let width = chunk_size(holes.len(), 1024);
    chunks(holes, width, |b, group| {
        for (hole, &s) in group.iter_mut().zip(&requests[b * width..]) {
            hole.place(s);
        }
    });
}

fn bulk(holes: &mut [&mut Hole], requests: &[usize], q: usize) -> usize {
    let starts = scan(requests.len(), |i| requests[i]);
    let limits = scan(holes.len(), |i| holes[i].available() - q + 1);
    let ranks = boundaries(&starts, &limits);
    let width = chunk_size(holes.len(), 128);
    chunks(holes, width, |b, group| {
        for (k, hole) in group.iter_mut().enumerate() {
            let i = b * width + k;
            let (first, end) = (ranks[i], ranks[i + 1]);
            if end - first > 8192 {
                let base = hole.cursor;
                let blocks = generate(end - first, |offset| {
                    let starts = &starts;
                    (first + offset..end).map(move |j| {
                        let a = base + (starts[j] - starts[first]);
                        (a, a + requests[j], false)
                    })
                });
                if hole.pieces.is_empty() {
                    hole.pieces = blocks;
                } else {
                    hole.pieces.extend(blocks);
                }
                hole.cursor += starts[end] - starts[first];
            } else {
                for &s in &requests[first..end] {
                    hole.place(s);
                }
            }
        }
    });
    ranks[holes.len()]
}

// Match the smallest requests with the largest eligible holes. In any
// sorted prefix the excess of holes over fitting requests must be skipped.
// The largest such deficit suffices for every prefix simultaneously.
fn match_tail(small: &mut [&mut Hole], rest: &mut [usize]) -> usize {
    if rest.is_empty()
        || small.is_empty()
        || *rest.iter().min().unwrap() > small.iter().map(|h| h.available()).max().unwrap()
    {
        return small.len();
    }
    #[cfg(feature = "rayon")]
    {
        use rayon::prelude::*;
        rayon::join(
            || rest.par_sort_unstable(),
            || small.par_sort_unstable_by_key(|h| (h.available(), h.index)),
        );
    }
    #[cfg(not(feature = "rayon"))]
    {
        rest.sort_unstable();
        small.sort_unstable_by_key(|h| (h.available(), h.index));
    }
    let width = chunk_size(small.len(), 1024);
    let mut deficits = vec![0usize; small.len().div_ceil(width)];
    chunks(&mut deficits, 1, |b, slot| {
        let start = b * width;
        let mut seen = rest.partition_point(|&s| s <= small[start].available());
        for (k, h) in small[start..small.len().min(start + width)]
            .iter()
            .enumerate()
        {
            while seen < rest.len() && rest[seen] <= h.available() {
                seen += 1;
            }
            slot[0] = slot[0].max((start + k + 1).saturating_sub(seen));
        }
    });
    let skip = deficits.into_iter().max().unwrap();
    one_each(&mut small[skip..], rest);
    skip
}

pub(super) fn allocate(sizes: &[usize], memory: &[Interval]) -> Vec<Interval> {
    let mut requests = buckets(sizes);
    let mut slots: Vec<_> = memory
        .iter()
        .enumerate()
        .map(|(index, &(cursor, end, _))| Hole {
            index,
            cursor,
            end,
            ..Hole::default()
        })
        .collect();
    let mut waiting: Vec<Vec<&mut Hole>> = (0..LEVELS).map(|_| vec![]).collect();
    for hole in &mut slots {
        if memory[hole.index].2 {
            waiting[level(hole.available())].push(hole);
        }
    }
    let mut big = Vec::new();
    for l in (0..LEVELS).rev() {
        let q = 1usize.checked_shl(l as u32).unwrap_or(usize::MAX);
        let mut small = Vec::new();
        for h in waiting[l].drain(..) {
            if h.available() == q {
                big.push(h);
            } else {
                small.push(h);
            }
        }
        let req = &mut requests[l];
        let mut cursor = 0;
        // After exhausting the safe starts, each remaining hole has < 2q
        // bytes. Two more placements of size > q/2 bring it below q.
        for round in 0..3 {
            let count = big.len().min(req.len() - cursor);
            if count == 0 {
                break;
            }
            let mut group = big.split_off(big.len() - count);
            if round == 0 && count < req.len() - cursor {
                cursor += bulk(&mut group, &req[cursor..], q);
            } else {
                one_each(&mut group, &req[cursor..]);
                cursor += count;
            }
            for h in group {
                let rem = h.available();
                if rem >= q {
                    big.push(h);
                } else if rem > q / 2 {
                    small.push(h);
                } else if rem > 0 {
                    waiting[level(rem)].push(h);
                }
            }
        }
        debug_assert!(cursor == req.len() || big.is_empty());
        let skip = match_tail(&mut small, &mut req[cursor..]);
        for h in small.drain(skip..) {
            if h.available() > 0 {
                waiting[level(h.available())].push(h);
            }
        }
        big.extend(small);
    }
    let ends = scan(slots.len(), |i| {
        slots[i].pieces.len() + usize::from(slots[i].available() > 0)
    });
    render(&ends, |i, k| {
        let slot = &slots[i];
        slot.pieces
            .get(k)
            .copied()
            .unwrap_or((slot.cursor, slot.end, memory[i].2))
    })
}
