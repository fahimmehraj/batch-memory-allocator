//! Sequential batch baseline, independent of the parallel implementation.
//! Each input interval is a separate region, as in the first-fit baseline.

type Interval = (usize, usize, bool);

/// Pack the batch in input order if the safe starting positions suffice.
/// Otherwise use descending size classes and match the residual requests.
/// Positive request sizes and sorted, disjoint, nonempty intervals are required.
pub fn batch_allocator(r: &[usize], m: &[Interval]) -> Vec<Interval> {
    if r.is_empty() {
        return m.to_vec();
    }
    let q = *r.iter().max().unwrap();
    let mut prefix = Vec::with_capacity(r.len() + 1);
    let mut bytes = 0usize;
    prefix.push(0);
    for &s in r {
        assert!(s > 0);
        // Saturation is safe: no request starting at usize::MAX can fit.
        bytes = bytes.saturating_add(s);
        prefix.push(bytes);
    }
    // A hole of H bytes offers H - q + 1 possible starting positions
    // for a q-byte request. Concatenate these ranges in prefix space.
    // A request assigned by its start cannot extend past the real hole.
    let mut limit = 0;
    let mut ends = Vec::with_capacity(m.len());
    for &(a, b, free) in m {
        if free {
            limit += (b - a).saturating_sub(q - 1);
        }
        ends.push(limit);
    }
    if prefix[r.len() - 1] >= limit {
        return by_class(r, m);
    }
    // Merge the two prefix arrays to find each hole's request range.
    let mut end_ranks = Vec::with_capacity(m.len());
    let mut i = 0;
    for e in ends {
        while i < r.len() && prefix[i] < e {
            i += 1;
        }
        end_ranks.push(i);
    }
    let mut out = Vec::with_capacity(r.len() + m.len());
    let mut start = 0;
    for (&(a, b, free), end) in m.iter().zip(end_ranks) {
        let base = prefix[start];
        for j in start..end {
            out.push((a + (prefix[j] - base), a + (prefix[j + 1] - base), false));
        }
        let tail = a + (prefix[end] - base);
        if tail < b {
            out.push((tail, b, free));
        }
        start = end;
    }
    out
}

fn level(x: usize) -> usize {
    (usize::BITS - (x - 1).leading_zeros()) as usize
}

fn by_class(r: &[usize], m: &[Interval]) -> Vec<Interval> {
    let mut req = vec![Vec::<usize>::new(); usize::BITS as usize + 1];
    let mut wait = vec![Vec::<usize>::new(); usize::BITS as usize + 1];
    for &s in r {
        req[level(s)].push(s);
    }
    let mut pieces = vec![Vec::<Interval>::new(); m.len()];
    let mut rem = vec![0; m.len()];
    for (j, &(a, b, f)) in m.iter().enumerate() {
        if f {
            rem[j] = b - a;
            wait[level(rem[j])].push(j);
        }
    }
    let mut big = Vec::<usize>::new();
    for l in (0..req.len()).rev() {
        let q = 1usize.checked_shl(l as u32).unwrap_or(usize::MAX);
        // Requests in this class have q/2 < size <= q. Holes carried
        // over from higher classes can already accommodate any such request.
        // A newly activated hole below q can take at most one.
        let mut small = Vec::<usize>::new();
        for j in wait[l].drain(..) {
            if rem[j] == q {
                big.push(j);
            } else {
                small.push(j);
            }
        }
        let requests = &mut req[l];
        let mut cur = 0;
        let mut place = |j: usize, s: usize, rem: &mut [usize]| {
            let a = m[j].1 - rem[j];
            pieces[j].push((a, a + s, false));
            rem[j] -= s;
        };
        // If the first pass exhausts the virtual ranges, each hole has
        // less than 2q left. At most two further one-per-hole passes
        // bring every remaining capacity below q, or exhaust the requests.
        for rep in 0..3 {
            let count = big.len().min(requests.len() - cur);
            if count == 0 {
                break;
            }
            let group = big.split_off(big.len() - count);
            if rep == 0 && count < requests.len() - cur {
                // Serial equivalent of merging the request and budget prefixes.
                let (mut pos, mut limit) = (0usize, 0);
                for &j in &group {
                    limit += rem[j] - q + 1;
                    while cur < requests.len() && pos < limit {
                        let s = requests[cur];
                        place(j, s, &mut rem);
                        pos = pos.saturating_add(s);
                        cur += 1;
                    }
                }
            } else {
                for &j in &group {
                    place(j, requests[cur], &mut rem);
                    cur += 1;
                }
            }
            for j in group {
                let x = rem[j];
                if x >= q {
                    big.push(j);
                } else if x > q / 2 {
                    small.push(j);
                } else if x > 0 {
                    wait[level(x)].push(j);
                }
            }
        }
        let rest = &mut requests[cur..];
        assert!(rest.is_empty() || big.is_empty());
        if !rest.is_empty()
            && !small.is_empty()
            && *rest.iter().min().unwrap() <= small.iter().map(|&j| rem[j]).max().unwrap()
        {
            rest.sort_unstable();
            small.sort_unstable_by_key(|&j| (rem[j], j));
            // Merge ascending. A running maximum of holes minus requests
            // gives the number of holes to skip in the sorted pairing.
            let (mut skip, mut seen) = (0usize, 0usize);
            for (i, &j) in small.iter().enumerate() {
                while seen < rest.len() && rest[seen] <= rem[j] {
                    seen += 1;
                }
                skip = skip.max((i + 1).saturating_sub(seen));
            }
            for (j, &s) in small.drain(skip..).zip(rest.iter()) {
                place(j, s, &mut rem);
                if rem[j] > 0 {
                    wait[level(rem[j])].push(j);
                }
            }
        }
        // No more requests from this class fit. Each unused small hole
        // is now big enough for every request in the next smaller class.
        big.extend(small);
    }
    let mut out = Vec::with_capacity(m.len() + r.len());
    for (j, &(a, b, f)) in m.iter().enumerate() {
        if !f {
            out.push((a, b, false));
            continue;
        }
        out.extend_from_slice(&pieces[j]);
        if rem[j] > 0 {
            out.push((b - rem[j], b, true));
        }
    }
    out
}
