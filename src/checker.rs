type Interval = (usize, usize, bool);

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
            let (lo, hi, is_free) = output.next()
                .ok_or_else(|| format!("output ends early at address {cursor}"))?;

            if lo != cursor {
                return Err(format!("expected interval to start at {cursor}, found {lo}"));
            }
            if hi <= lo || hi > end {
                return Err(format!("invalid piece [{lo}, {hi}) inside [{start}, {end})"));
            }
            if !was_free && is_free {
                return Err(format!("originally occupied memory [{lo}, {hi}) became free"));
            }
            if was_free && !is_free {
                placed.push(hi - lo);
            }

            cursor = hi;
        }
    }

    if let Some((lo, hi, _)) = output.next() {
        return Err(format!("unexpected interval [{lo}, {hi}) after the input pool"));
    }
    if placed.len() != sizes.len() {
        return Err(format!("requested {} blocks, found {}", sizes.len(), placed.len()));
    }

    let mut requested = sizes.to_vec();
    requested.sort();
    placed.sort();

    for (want, got) in requested.into_iter().zip(placed) {
        if want != got {
            return Err(format!("block sizes differ in sorted order: expected {want}, found {got}"));
        }
    }

    Ok(())
}