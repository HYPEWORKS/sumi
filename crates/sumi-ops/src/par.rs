//! Splitting work over the machine's cores.

use std::sync::OnceLock;

/// The number of threads parallel work uses: one per core, or `SUMI_THREADS` (to measure
/// what a machine with fewer cores would see).
pub fn threads() -> usize {
    static THREADS: OnceLock<usize> = OnceLock::new();
    *THREADS.get_or_init(|| {
        std::env::var("SUMI_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|&n| n > 0)
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
    })
}

/// Runs `f` over bands of the rows of `data` (rows of `row_len` items) on up to `bands`
/// threads at once, the calling thread taking the first band. `f` gets the index of its
/// first row and its rows.
///
/// Threads are scoped, so `data` can be borrowed (the frame being drawn); starting them
/// costs about 10 µs each.
pub fn bands<T: Send>(
    data: &mut [T],
    row_len: usize,
    bands: usize,
    f: impl Fn(usize, &mut [T]) + Sync,
) {
    let rows = data.len().checked_div(row_len).unwrap_or(0);
    let bands = bands.clamp(1, rows.max(1));
    if bands == 1 || rows < 2 {
        f(0, data);
        return;
    }
    let per = rows.div_ceil(bands);
    std::thread::scope(|scope| {
        let mut chunks = data.chunks_mut(per * row_len).enumerate();
        let first = chunks.next();
        for (i, chunk) in chunks {
            let f = &f;
            scope.spawn(move || f(i * per, chunk));
        }
        if let Some((_, chunk)) = first {
            f(0, chunk);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_once_with_its_index() {
        for bands_n in [1, 3, 7, 64] {
            let mut data = vec![0usize; 10 * 37];
            bands(&mut data, 10, bands_n, |first, rows| {
                for (r, row) in rows.chunks_mut(10).enumerate() {
                    row.fill(first + r + 1);
                }
            });
            for (r, row) in data.chunks(10).enumerate() {
                assert!(row.iter().all(|&v| v == r + 1), "{bands_n} bands, row {r}");
            }
        }
    }
}
