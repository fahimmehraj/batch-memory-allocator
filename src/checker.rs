use crate::Interval;

pub fn check_all_placed(
    sizes: &[usize],
    before: &[Interval],
    after: &[Interval],
) -> Result<(), String> {
    let mut output = after.iter().copied();
    let mut placed = Vec::new();

    for &(start, end, was_free) in before {
        let mut cursor = start;

        while cursor < end {
            let (lo, hi, is_free) = output
                .next()
                .ok_or_else(|| format!("output ends early at address {cursor}"))?;

            if lo != cursor {
                return Err(format!(
                    "expected interval to start at {cursor}, found {lo}"
                ));
            }
            if hi <= lo || hi > end {
                return Err(format!(
                    "invalid piece [{lo}, {hi}) inside [{start}, {end})"
                ));
            }
            if !was_free && is_free {
                return Err(format!(
                    "originally occupied memory [{lo}, {hi}) became free"
                ));
            }
            if was_free && !is_free {
                placed.push(hi - lo);
            }

            cursor = hi;
        }
    }

    if let Some((lo, hi, _)) = output.next() {
        return Err(format!(
            "unexpected interval [{lo}, {hi}) after the input pool"
        ));
    }
    if placed.len() != sizes.len() {
        return Err(format!(
            "requested {} blocks, found {}",
            sizes.len(),
            placed.len()
        ));
    }

    let mut requested = sizes.to_vec();
    requested.sort();
    placed.sort();

    for (want, got) in requested.into_iter().zip(placed) {
        if want != got {
            return Err(format!(
                "block sizes differ in sorted order: expected {want}, found {got}"
            ));
        }
    }

    Ok(())
}

/// Validate a possibly partial batch. Each hole must contain exact requests
/// followed by at most one free tail. Return (placed requests, placed bytes).
pub fn check_maximal(
    sizes: &[usize],
    before: &[Interval],
    after: &[Interval],
) -> Result<(usize, usize), String> {
    let mut remaining = std::collections::BTreeMap::new();
    for &size in sizes {
        *remaining.entry(size).or_insert(0usize) += 1;
    }
    let mut output = after.iter().copied();
    let (mut count, mut bytes, mut largest) = (0, 0, 0);
    for &(start, end, free) in before {
        if !free {
            if output.next() != Some((start, end, false)) {
                return Err(format!("occupied interval [{start}, {end}) changed"));
            }
            continue;
        }
        let mut cursor = start;
        while cursor < end {
            let (lo, hi, unused) = output
                .next()
                .ok_or_else(|| format!("output ends early at address {cursor}"))?;
            if lo != cursor || hi <= lo || hi > end {
                return Err(format!(
                    "invalid interval [{lo}, {hi}) at {cursor} in [{start}, {end})"
                ));
            }
            let size = hi - lo;
            if unused {
                if hi != end {
                    return Err(format!("free space at {lo} must extend to {end}"));
                }
                largest = largest.max(size);
            } else {
                let n = remaining
                    .get_mut(&size)
                    .filter(|n| **n > 0)
                    .ok_or_else(|| format!("no remaining request for {size} bytes at {lo}"))?;
                *n -= 1;
                count += 1;
                bytes += size;
            }
            cursor = hi;
        }
    }
    if output.next().is_some() {
        return Err("extra output after the input pool".into());
    }
    if let Some((size, _)) = remaining.range(..=largest).find(|(_, n)| **n > 0) {
        return Err(format!(
            "skipped {size} bytes despite a {largest}-byte hole"
        ));
    }
    Ok((count, bytes))
}
