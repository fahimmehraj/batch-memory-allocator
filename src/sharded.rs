//! Independent largest-fit packing of contiguous shards of the memory map.
//! Equal-sized requests are interchangeable in the interval-list API.
use crate::parallel::{
    blocks::{chunk_size, chunks, generate},
    parallel_allocator,
};
use std::collections::BTreeMap;

type Interval = (usize, usize, bool);
const GRAIN: usize = 8192;
type Mask = u128;
const K: usize = Mask::BITS as usize;
type Counts = [usize; K];
const TAIL: u8 = K as u8;

struct Summary {
    free: usize,
    largest: usize,
    shift: u32,
    dense: Counts,
    other: BTreeMap<usize, usize>,
}

impl Summary {
    fn new() -> Self {
        Self {
            free: 0,
            largest: 0,
            shift: 0,
            dense: [0; K],
            other: BTreeMap::new(),
        }
    }

    fn collect(&mut self, sizes: &[usize], memory: &[Interval]) {
        // Normalize common power-of-two units (e.g. 16-byte multiples)
        // without rounding. Cap the shift so every dense key fits in usize.
        let bits = sizes.iter().fold(0, |bits, &s| bits | s);
        if bits > K {
            self.shift = bits.trailing_zeros().min(K.leading_zeros());
        }
        // The OR bounds every key from above. For a dense batch, skip
        // distinct counting and tree lookups in the histogram loop.
        if bits >> self.shift <= K {
            if let Some(&s) = sizes.first().filter(|&&s| sizes.iter().all(|&x| x == s)) {
                assert!(s > 0);
                self.dense[(s >> self.shift) - 1] = sizes.len();
            } else {
                for &s in sizes {
                    assert!(s > 0);
                    self.dense[(s >> self.shift) - 1] += 1;
                }
            }
        } else {
            let mut distinct = 0;
            for &size in sizes {
                assert!(size > 0);
                let units = size >> self.shift;
                if units <= K {
                    distinct += usize::from(self.dense[units - 1] == 0);
                    self.dense[units - 1] += 1;
                } else {
                    *self.other.entry(size).or_default() += 1;
                }
                if distinct + self.other.len() > K {
                    // The caller will delegate the entire input to the general allocator.
                    return;
                }
            }
        }
        for &(a, b, free) in memory {
            if free {
                self.free += b - a;
                self.largest = self.largest.max(b - a);
            }
        }
    }
}

struct Catalog {
    keys: Counts,
    shift: Option<u32>,
}

impl Catalog {
    fn combine(parts: &[Summary]) -> Option<(Self, Counts)> {
        let mut counts = [0; K];
        let shift = parts[0].shift;
        if parts.iter().all(|p| p.other.is_empty() && p.shift == shift) {
            for part in parts {
                add(&mut counts, &part.dense);
            }
            let keys = std::array::from_fn(|i| (i + 1) << shift);
            return Some((
                Self {
                    keys,
                    shift: Some(shift),
                },
                counts,
            ));
        }
        // With sparse keys or different local units, merge in bytes.
        let mut other = BTreeMap::new();
        for part in parts {
            for (i, &count) in part.dense.iter().enumerate() {
                if count > 0 {
                    *other.entry((i + 1) << part.shift).or_insert(0) += count;
                }
            }
            for (&size, &count) in &part.other {
                *other.entry(size).or_insert(0) += count;
            }
            if other.len() > K {
                return None;
            }
        }
        let mut keys = [usize::MAX; K];
        for (i, (size, count)) in other.into_iter().enumerate() {
            keys[i] = size;
            counts[i] = count;
        }
        Some((Self { keys, shift: None }, counts))
    }

    // Bit i is set if the size at index i fits. Intersecting with the
    // live requests then finding the top set bit selects the largest fit.
    fn fitting(&self, capacity: usize) -> Mask {
        let n = if let Some(shift) = self.shift {
            (capacity >> shift).min(K)
        } else {
            self.keys.partition_point(|&s| s <= capacity)
        };
        if n == K { Mask::MAX } else { (1 << n) - 1 }
    }
}

fn add(sum: &mut Counts, counts: &Counts) {
    for (dst, &n) in sum.iter_mut().zip(counts) {
        *dst += n;
    }
}

struct Bag {
    counts: Counts,
    active: Mask,
}

impl Bag {
    fn new(counts: Counts) -> Self {
        let mut active = 0;
        for (i, &count) in counts.iter().enumerate() {
            active |= Mask::from(count != 0) << i;
        }
        Self { counts, active }
    }

    // Each byte describes one output interval. A key denotes a placed block.
    // TAIL copies the unconsumed part of the input interval with its original flag.
    fn pack(&mut self, catalog: &Catalog, mut space: usize, plan: &mut Vec<u8>) -> usize {
        while space > 0 {
            let fit = self.active & catalog.fitting(space);
            if fit == 0 {
                plan.push(TAIL);
                break;
            }
            let i = K - 1 - fit.leading_zeros() as usize;
            let size = catalog.keys[i];
            let take = self.counts[i].min(space / size);
            plan.extend(std::iter::repeat_n(i as u8, take));
            space -= take * size;
            self.counts[i] -= take;
            if self.counts[i] == 0 {
                self.active &= !(1 << i);
            }
        }
        space
    }
}

struct Shard<'a> {
    memory: &'a [Interval],
    free_start: usize,
    free_end: usize,
    bag: Bag,
    plan: Vec<u8>,
    max_tail: usize,
}

impl Shard<'_> {
    fn plan(&mut self, catalog: &Catalog, counts: &Counts, total: usize) {
        // Differences of cumulative quotas telescope to the exact multiplicity
        // of each size. Use wide arithmetic only when the product needs it.
        let quota = |count: usize, prefix: usize| match count.checked_mul(prefix) {
            Some(x) => x / total,
            None => (count as u128 * prefix as u128 / total as u128) as usize,
        };
        self.bag = Bag::new(counts.map(|n| quota(n, self.free_end) - quota(n, self.free_start)));
        self.plan
            .reserve(self.memory.len() + self.bag.counts.iter().sum::<usize>());
        for &(a, b, free) in self.memory {
            if free {
                let left = self.bag.pack(catalog, b - a, &mut self.plan);
                self.max_tail = self.max_tail.max(left);
            } else {
                self.plan.push(TAIL);
            }
        }
    }

    // Only visited if another shard has a skipped request that fits here.
    fn repair(&mut self, catalog: &Catalog, pool: &mut Bag) {
        let old = std::mem::take(&mut self.plan);
        self.plan.reserve(old.len());
        let mut tags = old.into_iter();
        for &(mut a, b, free) in self.memory {
            while a < b {
                let t = tags.next().unwrap();
                if t == TAIL {
                    if free {
                        pool.pack(catalog, b - a, &mut self.plan);
                    } else {
                        self.plan.push(TAIL);
                    }
                    break;
                }
                a += catalog.keys[t as usize];
                self.plan.push(t);
            }
        }
    }

    fn intervals<'a>(&'a self, catalog: &'a Catalog) -> impl Iterator<Item = Interval> + 'a {
        let mut memory = self.memory.iter().copied();
        let (mut cursor, mut end, mut free) = (0, 0, false);
        self.plan.iter().map(move |&tag| {
            if cursor == end {
                (cursor, end, free) = memory.next().unwrap();
            }
            let start = cursor;
            if tag == TAIL {
                cursor = end;
                (start, end, free)
            } else {
                cursor += catalog.keys[tag as usize];
                (start, cursor, false)
            }
        })
    }
}

// A single dominant hole would give one worker all the output. Instead,
// locate each output chunk in a short list of runs of equal-sized blocks.
fn one_hole(
    memory: &[Interval],
    index: usize,
    catalog: &Catalog,
    counts: &Counts,
    n: usize,
    bytes: usize,
) -> Vec<Interval> {
    let (start, end, _) = memory[index];
    let mut runs = Vec::new();
    let (mut rank, mut addr) = (index, start);
    for (&size, &count) in catalog.keys.iter().zip(counts) {
        if count > 0 {
            runs.push((rank, addr, size));
            rank += count;
            addr += count * size;
        }
    }
    let tail = usize::from(start + bytes < end);
    let len = memory.len() - 1 + n + tail;
    generate(len, |offset| {
        let mut run = runs
            .partition_point(|&(r, _, _)| r <= offset)
            .saturating_sub(1);
        let runs = &runs;
        (offset..).map(move |i| {
            if i < index {
                memory[i]
            } else if i < index + n {
                if run + 1 < runs.len() && i == runs[run + 1].0 {
                    run += 1;
                }
                let (base, a, size) = runs[run];
                let lo = a + (i - base) * size;
                (lo, lo + size, false)
            } else if i == index + n && tail == 1 {
                (start + bytes, end, true)
            } else {
                memory[i - n - tail + 1]
            }
        })
    })
}

/// Pack positive requests into sorted, disjoint, nonempty intervals. Requests
/// may be reordered. No skipped size fits any final free interval. The result
/// is independent of the thread count. More than 128 distinct sizes use the
/// existing general-purpose allocator.
pub fn sharded_allocator(sizes: &[usize], memory: &[Interval]) -> Vec<Interval> {
    if sizes.is_empty() {
        return memory.to_vec();
    }
    // Logical boundaries depend only on input dimensions. Scheduling several
    // shards per task also bounds thread creation in the scoped backend.
    let n = sizes.len().max(memory.len()).div_ceil(GRAIN);
    let width = chunk_size(n, 1);
    let mut parts: Vec<_> = (0..n).map(|_| Summary::new()).collect();
    let slice = |i: usize, len: usize| {
        let at = |j: usize| j * (len / n) + j.min(len % n);
        at(i)..at(i + 1)
    };
    chunks(&mut parts, width, |b, group| {
        for (j, part) in group.iter_mut().enumerate() {
            let i = b * width + j;
            part.collect(
                &sizes[slice(i, sizes.len())],
                &memory[slice(i, memory.len())],
            );
        }
    });
    let Some((catalog, mut counts)) = Catalog::combine(&parts) else {
        return parallel_allocator(sizes, memory);
    };
    let total: usize = parts.iter().map(|p| p.free).sum();
    let largest = parts.iter().map(|p| p.largest).max().unwrap();
    if Bag::new(counts).active & catalog.fitting(largest) == 0 {
        return generate(memory.len(), |start| memory[start..].iter().copied());
    }
    let bytes = counts
        .iter()
        .zip(&catalog.keys)
        .try_fold(0usize, |sum, (&n, &s)| sum.checked_add(n.checked_mul(s)?));
    if let Some(bytes) = bytes.filter(|&b| b <= largest) {
        let i = parts.iter().position(|p| p.largest == largest).unwrap();
        let range = slice(i, memory.len());
        let index = range
            .into_iter()
            .find(|&j| {
                let (a, b, free) = memory[j];
                free && b - a == largest
            })
            .unwrap();
        return one_hole(memory, index, &catalog, &counts, sizes.len(), bytes);
    }
    // Under overload, packing the largest sizes first can discard many
    // smaller requests. Give the shards the shortest ascending prefix that
    // covers the byte budget (or all requests), and keep the rest for repair.
    let mut leftover = [0; K];
    if bytes.is_none_or(|b| b > total) {
        let mut budget = total;
        for (i, count) in counts.iter_mut().enumerate() {
            let size = catalog.keys[i];
            let take = (*count).min(budget.div_ceil(size));
            leftover[i] = *count - take;
            *count = take;
            budget = budget.saturating_sub(take.saturating_mul(size));
        }
    }
    let mut prefix = 0;
    let mut shards: Vec<_> = parts
        .into_iter()
        .enumerate()
        .map(|(i, part)| {
            let free_start = prefix;
            prefix += part.free;
            Shard {
                memory: &memory[slice(i, memory.len())],
                free_start,
                free_end: prefix,
                bag: Bag::new([0; K]),
                plan: Vec::new(),
                max_tail: 0,
            }
        })
        .collect();
    chunks(&mut shards, width, |_, group| {
        for shard in group {
            shard.plan(&catalog, &counts, total);
        }
    });
    for shard in &shards {
        add(&mut leftover, &shard.bag.counts);
    }
    let mut pool = Bag::new(leftover);
    for shard in &mut shards {
        if pool.active & catalog.fitting(shard.max_tail) != 0 {
            shard.repair(&catalog, &mut pool);
        }
    }
    render(&shards, &catalog, width)
}

fn render(shards: &[Shard<'_>], catalog: &Catalog, width: usize) -> Vec<Interval> {
    // Each shard now knows its exact output length. Write disjoint slices
    // directly, even if an interval was exactly filled and has no tail.
    let len = shards.iter().map(|s| s.plan.len()).sum();
    let mut out = Vec::with_capacity(len);
    let mut rest = &mut out.spare_capacity_mut()[..len];
    let mut slices = Vec::with_capacity(shards.len());
    for shard in shards {
        let (dst, next) = rest.split_at_mut(shard.plan.len());
        slices.push(dst);
        rest = next;
    }
    chunks(&mut slices, width, |b, group| {
        for (j, dst) in group.iter_mut().enumerate() {
            let mut items = shards[b * width + j].intervals(catalog);
            for slot in dst.iter_mut() {
                slot.write(items.next().unwrap());
            }
        }
    });
    // SAFETY: the slices partition 0..len. All jobs completed and initialized
    // every slot above. A panicking worker unwinds before we change the length.
    unsafe {
        out.set_len(len);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checker::check_maximal;

    fn check(sizes: &[usize], memory: &[Interval]) -> (usize, usize) {
        check_maximal(sizes, memory, &sharded_allocator(sizes, memory)).unwrap()
    }

    #[test]
    fn boundaries_and_overflow() {
        let max = usize::MAX;
        assert_eq!(check(&[], &[(0, 2, true)]), (0, 0));
        assert_eq!(check(&[1], &[]), (0, 0));
        assert_eq!(check(&[2], &[(1, 2, true), (4, 10, false)]), (0, 0));
        assert_eq!(check(&[4, 6], &[(0, 8, true), (9, 13, true)]), (2, 10));
        assert_eq!(check(&[8, 4, 4], &[(0, 8, true)]), (2, 8));
        assert_eq!(check(&[max], &[(0, max, true)]), (1, max));
        assert_eq!(check(&[max, 1], &[(0, max, true)]), (1, max));
        assert_eq!(check(&[max - 1, 2, 1], &[(0, max, true)]), (2, max));
        let sizes = vec![max / 3; GRAIN + 1];
        assert_eq!(check(&sizes, &[(0, max, true)]), (3, max));
    }

    #[test]
    fn one_large_hole_and_exact_boundaries() {
        let sizes: Vec<_> = (0..7 * GRAIN).map(|i| 1 + i % K).collect();
        let bytes = sizes.iter().sum::<usize>();
        for extra in 0..=1 {
            let memory = [
                (0, 5, false),
                (7, 7 + bytes + extra, true),
                (bytes + 10, bytes + 12, true),
            ];
            assert_eq!(check(&sizes, &memory), (sizes.len(), bytes));
        }
    }

    #[test]
    fn repair_across_shards() {
        // Equal total free space. Only one shard has holes large enough
        // for the requests. Its local quota accounts for just half of them.
        let sizes = vec![2; GRAIN / 2];
        let mid = sizes.len() * 2;
        let mut memory: Vec<_> = (0..mid).map(|i| (i, i + 1, true)).collect();
        for i in 0..mid {
            memory.push((mid + 2 * i, mid + 2 * i + 2, i % 2 == 0));
        }
        assert_eq!(check(&sizes, &memory), (sizes.len(), mid));
    }

    #[test]
    fn fit_is_not_guaranteed_by_total_capacity() {
        // Greedy fills the first hole with 4. The alternative [3, 3]
        // and [4] places all three, illustrating maximality vs optimality.
        let memory = [(0, 6, true), (6, 10, true)];
        assert_eq!(check(&[4, 3, 3], &memory), (2, 7));
    }

    #[test]
    fn different_units_in_neighboring_shards() {
        let mut sizes = vec![1; GRAIN];
        sizes.extend(std::iter::repeat_n(256, GRAIN));
        let mid = GRAIN * 257 / 2;
        let memory = [(0, mid, true), (mid, GRAIN * 257, true)];
        assert_eq!(check(&sizes, &memory), (sizes.len(), GRAIN * 257));
    }

    #[test]
    fn sparse_keys_and_fallback() {
        for k in [1, 63, 64, 65, 127, 128, 129] {
            let sizes: Vec<_> = (0..2 * GRAIN + 1).map(|i| 1 + (i % k) * 73).collect();
            let memory: Vec<_> = (0..3000)
                .map(|i| (i * 20000, i * 20000 + 13500, true))
                .collect();
            check(&sizes, &memory);
            if k > K {
                assert_eq!(
                    sharded_allocator(&sizes, &memory),
                    parallel_allocator(&sizes, &memory)
                );
            }
        }
    }

    #[test]
    fn irregular_maps_and_size_distributions() {
        let mut state = 95837_u64;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as usize
        };
        for n in (1..200).chain([8191, 8192, 8193, 32769, 65537]) {
            for unit in [1, 16] {
                let sizes: Vec<_> = (0..n).map(|_| (1 + next() % 64) * unit).collect();
                let mut pos = 0;
                let memory: Vec<_> = (0..1 + n / 3)
                    .map(|_| {
                        let hi = pos + 1 + next() % (unit * 256);
                        let result = (pos, hi, next() % 4 != 0);
                        pos = hi + next() % 8;
                        result
                    })
                    .collect();
                check(&sizes, &memory);
            }
        }
    }

    #[test]
    #[should_panic]
    fn rejects_zero() {
        sharded_allocator(&[1, 0], &[(0, 3, true)]);
    }
}
