//! Contiguous chunks keep adjacent output writes on the same worker.
//! Cargo uses Rayon. The std-only build runs the same kernels with scoped
//! workers, so it can also be compiled with rustc without a package cache.

use super::Interval;
use std::mem::{self, MaybeUninit};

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
    let width = chunk_size(n, 32768);
    if width >= n || workers() == 1 {
        let mut v = Vec::with_capacity(n + 1);
        let mut sum = 0usize;
        v.push(sum);
        for i in 0..n {
            sum = sum.saturating_add(value(i));
            v.push(sum);
        }
        return v;
    }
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

/// The unwritten part of one contiguous output chunk. The direct path
/// fills it from the left, while the class pass follows ranges from the right.
pub(super) struct Output<'a>(&'a mut [MaybeUninit<Interval>]);

impl Output<'_> {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn write(&mut self, interval: Interval) {
        self.0[0].write(interval);
        self.0 = &mut mem::take(&mut self.0)[1..];
    }

    pub fn write_back(&mut self, interval: Interval) {
        let last = self.len() - 1;
        self.0[last].write(interval);
        self.0 = &mut mem::take(&mut self.0)[..last];
    }

    pub fn pack(&mut self, mut cursor: usize, sizes: &[usize]) -> usize {
        for (slot, &size) in self.0[..sizes.len()].iter_mut().zip(sizes) {
            slot.write((cursor, cursor + size, false));
            cursor += size;
        }
        self.0 = &mut mem::take(&mut self.0)[sizes.len()..];
        cursor
    }

    pub fn pack_back(&mut self, mut cursor: usize, sizes: &[usize]) -> usize {
        let start = self.len() - sizes.len();
        for (slot, &size) in self.0[start..].iter_mut().zip(sizes).rev() {
            slot.write((cursor - size, cursor, false));
            cursor -= size;
        }
        self.0 = &mut mem::take(&mut self.0)[..start];
        cursor
    }
}

/// Fill the final allocation directly. The callback receives the absolute
/// output rank of its first slot and must finish the entire chunk.
pub(super) fn generate(
    n: usize,
    width: usize,
    fill: impl Fn(usize, &mut Output<'_>) + Sync,
) -> Vec<Interval> {
    let mut out = Vec::with_capacity(n);
    chunks(&mut out.spare_capacity_mut()[..n], width, |i, block| {
        let mut dst = Output(block);
        fill(i * width, &mut dst);
        assert_eq!(dst.len(), 0, "incomplete allocator output");
    });
    // SAFETY: Output shortens its private slice only after writing those
    // slots. Every disjoint chunk is empty after the check, and chunks joins
    // all workers. If any worker panics, the vector stays at length zero.
    unsafe {
        out.set_len(n);
    }
    out
}
