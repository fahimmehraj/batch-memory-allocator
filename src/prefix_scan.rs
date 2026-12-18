//! Prefix repair with explicit virtual offsets. Sizes are positive and each
//! free interval is a separate hole in the ordered, disjoint memory map.

use crate::Interval;
use rayon::prelude::*;

// Keep one entry per input interval. Occupied intervals have zero capacity.
struct Placement<'a> {
    accepted: &'a [usize],
    remaining: usize,
    crossing: Option<usize>,
}

/// Place whole requests in virtual holes, then repair the deferred requests.
pub fn parallel(sizes: &[usize], memory: &[Interval]) -> Vec<Interval> {
    let (request_offsets, hole_offsets) = rayon::join(
        || exclusive_scan(sizes),
        || {
            let capacities: Vec<_> = memory
                .par_iter()
                .map(|&(start, end, free)| if free { end - start } else { 0 })
                .collect();
            exclusive_scan(&capacities)
        },
    );

    let first_request = merge_boundaries(&request_offsets[..sizes.len()], &hole_offsets);
    let placements: Vec<_> = hole_offsets
        .par_array_windows()
        .zip(first_request.par_array_windows())
        .map(
            |(&[hole_start, hole_end], &[request_start_idx, mut request_end_idx])| {
                // Only the last request starting here can cross the right edge.
                // Compare by subtraction since request offsets may have saturated.
                let mut crossing = None;
                if request_start_idx < request_end_idx {
                    let last_request = request_end_idx - 1;
                    let available = hole_end - request_offsets[last_request];

                    if sizes[last_request] > available {
                        crossing = Some(sizes[last_request]);
                        request_end_idx -= 1;
                    }
                }
                let used = request_offsets[request_end_idx] - request_offsets[request_start_idx];
                Placement {
                    accepted: &sizes[request_start_idx..request_end_idx],
                    remaining: hole_end - hole_start - used,
                    crossing,
                }
            },
        )
        .collect();

    let beyond = &sizes[first_request[memory.len()]..];
    let mut pending: Vec<_> = placements
        .par_iter()
        .filter_map(|placement| placement.crossing)
        .chain(beyond.par_iter().copied())
        .collect();
    pending.par_sort_unstable();
    let repairs = repair(&placements, &pending);

    // Pack both runs against the physical left edge in address order.
    (memory, &placements, repairs)
        .into_par_iter()
        .flat_map_iter(|(&(start, end, free), placement, repaired)| {
            let mut requests = placement.accepted.iter().chain(repaired);
            let mut cursor = start;
            std::iter::from_fn(move || {
                if cursor == end {
                    return None;
                }
                let left = cursor;
                if let Some(&size) = requests.next() {
                    cursor += size;
                    Some((left, cursor, false))
                } else {
                    cursor = end;
                    Some((left, end, free))
                }
            })
        })
        .collect()
}

// we roll our own scan implementation since rayon does not have a built-in implementation
fn exclusive_scan(values: &[usize]) -> Vec<usize> {
    let block = values.len().div_ceil(rayon::current_num_threads()).max(1);
    let mut totals: Vec<_> = values
        .par_chunks(block)
        .map(|chunk| chunk.iter().copied().fold(0, usize::saturating_add))
        .collect();

    let mut total = 0usize;
    for sum in &mut totals {
        let start = total;
        total = total.saturating_add(*sum);
        *sum = start;
    }

    let mut offsets = vec![0; values.len() + 1];
    offsets[values.len()] = total;
    offsets[..values.len()]
        .par_chunks_mut(block)
        .zip(values.par_chunks(block))
        .zip(totals)
        .for_each(|((out, chunk), mut prefix)| {
            for (offset, &value) in out.iter_mut().zip(chunk) {
                *offset = prefix;
                prefix = prefix.saturating_add(value);
            }
        });
    offsets
}

// For each boundary, find the first request starting at or after it.
// Binary search once per block, then merge the two sorted sequences.
fn merge_boundaries(starts: &[usize], boundaries: &[usize]) -> Vec<usize> {
    let block = boundaries.len().div_ceil(rayon::current_num_threads());
    let mut indices = vec![0; boundaries.len()];
    indices
        .par_chunks_mut(block)
        .zip(boundaries.par_chunks(block))
        .for_each(|(out, bounds)| {
            // binary search
            let mut i = starts.partition_point(|&x| x < bounds[0]);
            for (index, &boundary) in out.iter_mut().zip(bounds) {
                while i < starts.len() && starts[i] < boundary {
                    i += 1;
                }
                *index = i;
            }
        });
    indices
}

// First Fit Increasing. Once the smallest pending request fails to fit,
// no later request can use the rest of this hole.
fn repair<'a>(placements: &[Placement<'_>], pending: &'a [usize]) -> Vec<&'a [usize]> {
    let mut assignments = Vec::with_capacity(placements.len());
    let mut i = 0;

    for placement in placements {
        let mut capacity = placement.remaining;
        let start = i;
        while i < pending.len() && pending[i] <= capacity {
            capacity -= pending[i];
            i += 1;
        }
        assignments.push(&pending[start..i]);
    }

    assignments
}
