//! Contiguous chunks keep adjacent output writes on the same worker.
//! Cargo uses Rayon. The std-only build runs the same kernels with scoped
//! workers, so it can also be compiled with rustc without a package cache.

#[cfg(feature = "rayon")]
pub use rayon::current_num_threads as workers;

#[cfg(not(feature = "rayon"))]
pub fn workers() -> usize {
    use std::sync::OnceLock;
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("BATCH_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|&n| n > 0)
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from))
    })
}

pub fn chunk_size(n: usize, grain: usize) -> usize {
    let tasks = if cfg!(feature = "rayon") {
        4 * workers()
    } else {
        workers()
    };
    n.div_ceil(tasks).max(grain)
}

/// Invoke f(chunk number, chunk) on non-overlapping slices.
pub fn chunks<T: Send>(xs: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    if xs.len() <= width || workers() == 1 {
        for (i, block) in xs.chunks_mut(width).enumerate() {
            f(i, block);
        }
        return;
    }
    #[cfg(feature = "rayon")]
    {
        use rayon::prelude::*;
        xs.par_chunks_mut(width)
            .enumerate()
            .for_each(|(i, block)| f(i, block));
    }
    #[cfg(not(feature = "rayon"))]
    std::thread::scope(|scope| {
        let f = &f;
        let (first, rest) = xs.split_at_mut(width);
        for (i, block) in rest.chunks_mut(width).enumerate() {
            scope.spawn(move || f(i + 1, block));
        }
        f(0, first);
    });
}

/// Return an exclusive prefix array with the total in position n. Only
/// the small array of per-worker totals is scanned on the calling thread.
pub fn scan(n: usize, value: impl Fn(usize) -> usize + Sync) -> Vec<usize> {
    let width = chunk_size(n, 8192);
    let mut offsets = vec![0usize; n.div_ceil(width)];
    chunks(&mut offsets, 1, |i, sum| {
        let start = i * width;
        sum[0] = (start..n.min(start + width))
            .map(&value)
            .fold(0, usize::saturating_add);
    });
    let mut total = 0usize;
    for x in &mut offsets {
        let old = *x;
        *x = total;
        total = total.saturating_add(old);
    }
    let mut prefix = vec![0; n + 1];
    chunks(&mut prefix[..n], width, |i, block| {
        let mut acc = offsets[i];
        for (k, out) in block.iter_mut().enumerate() {
            *out = acc;
            acc = acc.saturating_add(value(i * width + k));
        }
    });
    prefix[n] = total;
    prefix
}

/// Initialize output directly in its final location without first writing
/// zeros to every record. A panic leaves the Vec at length zero.
pub fn generate<T: Copy + Send, I: Iterator<Item = T>>(
    n: usize,
    make: impl Fn(usize) -> I + Sync,
) -> Vec<T> {
    let width = chunk_size(n, 4096);
    let mut out = Vec::<T>::with_capacity(n);
    chunks(&mut out.spare_capacity_mut()[..n], width, |i, block| {
        let mut iter = make(i * width);
        for slot in block {
            slot.write(iter.next().expect("missing output record"));
        }
    });
    // SAFETY: chunks joins all workers. Each of the first n slots above
    // was written exactly once, or we unwound before reaching this point.
    unsafe {
        out.set_len(n);
    }
    out
}
