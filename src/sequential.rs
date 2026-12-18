use crate::{Interval, segment_tree::MaxSegmentTree};

// O(nm + n^2)
pub fn naive_allocator(sizes: &[usize], memory: &[Interval]) -> Vec<Interval> {
    let mut pool = memory.to_vec();

    for &size in sizes {
        // observe that the size of pool is always increasing by 1 after every request
        for (i, &(start, end, free)) in pool.iter().enumerate() {
            if !free || end - start < size {
                continue;
            }
            let split = start + size;
            pool[i] = (start, split, false);

            if split < end {
                pool.insert(i + 1, (split, end, true));
            }

            break;
        }
    }

    pool
}

// if we notice that allocations can only be made
// in initially free blocks of memory, we can skip
// iterating over the entire pool of memory
// for each request
// let h = num of free intervals in memory
// O(nh)
pub fn less_naive_allocator(sizes: &[usize], memory: &[Interval]) -> Vec<Interval> {
    // pool is an ordered set of intervals at some position
    // and the last element at some pool[i] represents the possibility
    // for an allocation by being free
    let mut pool: Vec<Vec<Interval>> = Vec::new();
    let mut initially_free_blocks = Vec::new();

    for (i, &(start, end, free)) in memory.iter().enumerate() {
        pool.push(vec![(start, end, free)]);
        if free {
            initially_free_blocks.push(i);
        }
    }

    for &size in sizes {
        // allocations can ONLY happen in an initially free block
        for &i in &initially_free_blocks {
            let pieces = &mut pool[i];
            let last = pieces.last_mut().unwrap();
            let (start, end, free) = *last;

            if !free || end - start < size {
                continue;
            }

            let split = start + size;
            *last = (start, split, false);
            if split < end {
                // future iteration will see this
                pieces.push((split, end, true));
            }

            break;
        }
    }

    pool.into_iter().flatten().collect()
}

// for each request we can obtain the free block with at least that size
// in logh time with the help of a segment tree
// O(nlogh)
pub fn segment_tree_allocator(sizes: &[usize], memory: &[Interval]) -> Vec<Interval> {
    let mut boxes = Vec::new();
    let mut free_boxes = Vec::new();
    let mut capacities = Vec::new();

    for (i, &(start, end, free)) in memory.iter().enumerate() {
        boxes.push(vec![(start, end, free)]);
        if free {
            free_boxes.push(i);
            capacities.push(end - start);
        }
    }

    let mut holes = MaxSegmentTree::new(&capacities);

    for &size in sizes {
        assert!(size > 0);
        let Some(hole) = holes.first_at_least(size) else {
            continue;
        };

        let pieces = &mut boxes[free_boxes[hole]];
        let tail = pieces.last_mut().unwrap();
        let (start, end, _) = *tail;
        let split = start + size;

        *tail = (start, split, false);
        if split < end {
            pieces.push((split, end, true));
        }

        holes.set(hole, end - split);
    }

    boxes.into_iter().flatten().collect()
}

/// First Fit Increasing on the entire batch of positive sizes. Once the
/// smallest request no longer fits a hole, we can skip the rest of that hole.
/// Count sizes up to 256 and use comparison sorting for larger keys.
pub fn first_fit_increasing(sizes: &[usize], memory: &[Interval]) -> Vec<Interval> {
    let mut out = Vec::with_capacity(sizes.len() + memory.len());
    let mut counts = [0usize; 256];
    if sizes.iter().all(|&v| v <= counts.len()) {
        for &size in sizes {
            counts[size - 1] += 1;
        }
        let mut i = 0;
        for &(mut start, end, free) in memory {
            if free {
                while i < counts.len() {
                    if counts[i] == 0 {
                        i += 1;
                        continue;
                    }
                    let size = i + 1;
                    let take = counts[i].min((end - start) / size);
                    if take == 0 {
                        break;
                    }
                    for _ in 0..take {
                        out.push((start, start + size, false));
                        start += size;
                    }
                    counts[i] -= take;
                    if counts[i] > 0 {
                        break;
                    }
                }
            }
            if start < end {
                out.push((start, end, free));
            }
        }
    } else {
        let mut sorted = sizes.to_vec();
        sorted.sort_unstable();
        let mut i = 0;
        for &(mut start, end, free) in memory {
            if free {
                while i < sorted.len() && sorted[i] <= end - start {
                    out.push((start, start + sorted[i], false));
                    start += sorted[i];
                    i += 1;
                }
            }
            if start < end {
                out.push((start, end, free));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checker::check_all_placed;

    type Allocator = fn(&[usize], &[Interval]) -> Vec<Interval>;

    fn run_suite(allocate: Allocator) {
        let check = |sizes: &[usize], memory: &[Interval]| {
            let output = allocate(sizes, memory);
            check_all_placed(sizes, memory, &output).unwrap();
        };

        check(&[4], &[(0, 4, true)]);

        check(&[6, 2, 2], &[(0, 4, true), (4, 8, false), (8, 16, true)]);

        check(&[1; 8], &[(0, 8, true)]);
    }

    #[test]
    fn naive() {
        run_suite(naive_allocator);
    }

    #[test]
    fn blocks() {
        run_suite(less_naive_allocator);
    }

    #[test]
    fn segment_tree() {
        run_suite(segment_tree_allocator);
    }
}
