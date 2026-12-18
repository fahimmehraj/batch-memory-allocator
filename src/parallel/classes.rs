//! Fallback for tight or fragmented pools. A live hole belongs to exactly
//! one bucket, so workers can mutate holes in a round without any locks.
use super::blocks::{chunk_size, chunks, generate, scan};
use super::{Interval, OUTPUT_GRAIN, boundaries};

const LEVELS: usize = usize::BITS as usize + 1;
fn level(n: usize) -> usize {
    (usize::BITS - (n - 1).leading_zeros()) as usize
}

#[derive(Default)]
struct Hole {
    index: usize,
    cursor: usize,
    end: usize,
    // (pass, run) of the last placement. Unused when count is zero.
    head: (usize, usize),
    count: usize,
}

impl Hole {
    fn available(&self) -> usize {
        self.end - self.cursor
    }
}

#[derive(Default, Clone)]
struct Bin {
    sizes: Vec<usize>,
    starts: Vec<usize>,
}

// Keep input order within each size class. First collect lengths and byte
// totals locally. Each chunk then owns disjoint ranges in every destination
// bin, so even the largest bin is populated by multiple workers.
fn buckets(sizes: &[usize]) -> Vec<Bin> {
    let width = chunk_size(sizes.len(), 16384);
    let mut local = vec![vec![(Vec::new(), 0usize); LEVELS]; sizes.len().div_ceil(width)];
    chunks(&mut local, 1, |i, b| {
        let start = i * width;
        for &s in &sizes[start..sizes.len().min(start + width)] {
            let (bin, bytes) = &mut b[0][level(s)];
            bin.push(s);
            *bytes = bytes.saturating_add(s);
        }
    });

    let mut bins = vec![Bin::default(); LEVELS];
    let mut jobs: Vec<Vec<_>> = (0..local.len()).map(|_| Vec::new()).collect();
    for (class, bin) in bins.iter_mut().enumerate() {
        let n = local.iter().map(|v| v[class].0.len()).sum::<usize>();
        if n == 0 {
            continue;
        }
        bin.sizes = vec![0; n];
        bin.starts = vec![0; n + 1];
        let mut remaining_sizes = &mut bin.sizes[..];
        let mut remaining_starts = &mut bin.starts[..];
        let mut base = 0usize;
        for (job, src) in jobs.iter_mut().zip(&local) {
            let (values, bytes) = &src[class];
            if values.is_empty() {
                continue;
            }
            let (dst, rest) = remaining_sizes.split_at_mut(values.len());
            remaining_sizes = rest;
            let (starts, rest) = remaining_starts.split_at_mut(values.len());
            remaining_starts = rest;
            job.push((values, dst, starts, base));
            base = base.saturating_add(*bytes);
        }
        remaining_starts[0] = base;
    }
    chunks(&mut jobs, 1, |_, job| {
        for (src, dst, starts, base) in &mut job[0] {
            dst.copy_from_slice(src);
            let mut acc = *base;
            for (&s, out) in src.iter().zip(starts.iter_mut()) {
                *out = acc;
                acc = acc.saturating_add(s);
            }
        }
    });
    bins
}

// One record per participating hole in a pass. Each nonempty range links
// to the previous one in that hole, across rounds and size classes.
#[derive(Default, Copy, Clone)]
struct Run {
    prev: (usize, usize),
    start: usize,
    end: usize,
}

struct Pass {
    class: usize,
    runs: Vec<Run>,
}

#[derive(Default)]
struct Plan {
    passes: Vec<Pass>,
}

impl Plan {
    fn assign(
        &mut self,
        holes: &mut [&mut Hole],
        class: usize,
        bin: &Bin,
        offset: usize,
        bulk: Option<usize>,
    ) -> usize {
        if holes.is_empty() {
            return 0;
        }
        // Only the first pass can use a prefix merge. Any later sorting
        // affects just the remaining suffix, which is placed one at a time.
        let ranks = if let Some(q) = bulk {
            debug_assert_eq!(offset, 0);
            let limits = scan(holes.len(), |i| holes[i].available() - q + 1);
            boundaries(&bin.starts, &limits)
        } else {
            vec![]
        };
        let n = holes.len();
        let width = chunk_size(n, 16384);
        let mut runs = vec![Run::default(); n];
        let id = self.passes.len();
        let mut parts = holes
            .chunks_mut(width)
            .zip(runs.chunks_mut(width))
            .collect::<Vec<_>>();
        chunks(&mut parts, 1, |b, pair| {
            let (group, records) = &mut pair[0];
            for (k, (hole, record)) in group.iter_mut().zip(records.iter_mut()).enumerate() {
                let j = b * width + k;
                let (start, end, bytes) = if bulk.is_some() {
                    let (first, end) = (ranks[j], ranks[j + 1]);
                    (first, end, bin.starts[end] - bin.starts[first])
                } else {
                    let first = offset + j;
                    (first, first + 1, bin.sizes[first])
                };
                if start < end {
                    *record = Run {
                        prev: hole.head,
                        start,
                        end,
                    };
                    hole.head = (id, j);
                    hole.count += end - start;
                    hole.cursor += bytes;
                }
            }
        });
        self.passes.push(Pass { class, runs });
        if bulk.is_some() { ranks[n] } else { n }
    }

    // Each output chunk walks backwards through the ranges of its holes.
    // Use prefix differences to skip work assigned to the chunk on the right.
    fn render(self, slots: &[Hole], memory: &[Interval], bins: &[Bin]) -> Vec<Interval> {
        let ends = scan(slots.len(), |i| {
            slots[i].count + usize::from(slots[i].available() > 0)
        });
        let n = ends[slots.len()];
        generate(n, chunk_size(n, OUTPUT_GRAIN), |start, out| {
            let mut stop = start + out.len();
            let mut i = ends.partition_point(|&e| e < stop);
            while start < stop {
                i -= 1;
                let hole = &slots[i];
                let mut addr = hole.cursor;
                let mut past = ends[i] + hole.count;
                if stop > past {
                    out.write_back((addr, hole.end, memory[i].2));
                    stop -= 1;
                }
                let mut next = hole.head;
                while start.max(ends[i]) < stop {
                    let (p, j) = next;
                    let pass = &self.passes[p];
                    let run = &pass.runs[j];
                    next = run.prev;
                    let first = past - (run.end - run.start);
                    let bin = &bins[pass.class];
                    if first >= stop {
                        // Singleton ranges may come from a sorted tail.
                        addr -= if run.end - run.start == 1 {
                            bin.sizes[run.start]
                        } else {
                            bin.starts[run.end] - bin.starts[run.start]
                        };
                    } else {
                        let from = first.max(start);
                        let hi = run.end - (past - stop);
                        if hi < run.end {
                            addr -= bin.starts[run.end] - bin.starts[hi];
                        }
                        addr = out.pack_back(addr, &bin.sizes[hi - (stop - from)..hi]);
                        stop = from;
                    }
                    past = first;
                }
            }
        })
    }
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
    deficits.into_iter().max().unwrap()
}

pub(super) fn allocate(sizes: &[usize], memory: &[Interval]) -> Vec<Interval> {
    let mut bins = buckets(sizes);
    let mut plan = Plan::default();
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
        let bin = &mut bins[l];
        let mut cursor = 0;
        // After exhausting the safe starts, each remaining hole has < 2q
        // bytes. Two more placements of size > q/2 bring it below q.
        for round in 0..3 {
            let count = big.len().min(bin.sizes.len() - cursor);
            if count == 0 {
                break;
            }
            let mut group = big.split_off(big.len() - count);
            let bulk = (round == 0 && count < bin.sizes.len() - cursor).then_some(q);
            cursor += plan.assign(&mut group, l, bin, cursor, bulk);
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
        debug_assert!(cursor == bin.sizes.len() || big.is_empty());
        let skip = match_tail(&mut small, &mut bin.sizes[cursor..]);
        plan.assign(&mut small[skip..], l, bin, cursor, None);
        for h in small.drain(skip..) {
            if h.available() > 0 {
                waiting[level(h.available())].push(h);
            }
        }
        big.extend(small);
    }
    plan.render(&slots, memory, &bins)
}
