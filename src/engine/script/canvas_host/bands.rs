//! Large canvas paints divided into bands of rows on several threads.
//!
//! A page that builds its textures while it loads paints pictures of a megapixel one after
//! another on the script's thread. Every pixel depends only on its own backdrop and position, so
//! the bands give the same bytes in any order.
use std::sync::Mutex;

/// Starting threads costs more than painting fewer pixels than this.
const MIN_PIXELS: usize = 96 * 1024;
const PIXELS_PER_THREAD: usize = 48 * 1024;
const MAX_THREADS: usize = 8;

/// How many threads, with the calling one, are worth it for `pixels`.
pub(super) fn threads_for(pixels: usize) -> usize {
    if pixels < MIN_PIXELS {
        return 1;
    }
    (pixels / PIXELS_PER_THREAD).min(available_threads())
}

/// Half of the machine at most, and never so many that starting them dominates.
pub(super) fn available_threads() -> usize {
    let available = std::thread::available_parallelism().map_or(1, usize::from);
    (available / 2).clamp(1, MAX_THREADS)
}

/// Calls `paint` with the first row and the bytes of each band of `bitmap`.
pub(super) fn paint(bitmap: &mut [u8], row_bytes: usize, paint: impl Fn(usize, &mut [u8]) + Sync) {
    let threads = threads_for(bitmap.len() / 4);
    if threads < 2 || row_bytes == 0 {
        paint(0, bitmap);
        return;
    }
    // More bands than threads: a busy core then holds up little of the picture.
    let rows = (bitmap.len() / row_bytes).div_ceil(threads * 2).max(1);
    let bands = Mutex::new(bitmap.chunks_mut(rows * row_bytes).enumerate());
    let work = || {
        loop {
            let next = bands
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .next();
            let Some((index, band)) = next else { return };
            paint(index * rows, band);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..threads {
            // The calling thread paints whatever no other thread takes.
            let _ = std::thread::Builder::new()
                .name("breeze-canvas-paint".into())
                .spawn_scoped(scope, work);
        }
        work();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_painted_once_with_its_own_position() {
        for [width, height] in [[3, 5], [700, 401], [1, 200_000]] {
            let mut bitmap = vec![0; width * height * 4];
            paint(&mut bitmap, width * 4, |first, band| {
                for (row, bytes) in band.chunks_exact_mut(width * 4).enumerate() {
                    for byte in bytes {
                        *byte += 1 + ((first + row) % 250) as u8;
                    }
                }
            });
            for (row, bytes) in bitmap.chunks_exact(width * 4).enumerate() {
                assert!(bytes.iter().all(|&byte| byte == 1 + (row % 250) as u8));
            }
        }
    }

    #[test]
    fn small_paints_stay_on_the_calling_thread() {
        assert_eq!(threads_for(MIN_PIXELS - 1), 1);
        assert!(threads_for(usize::MAX) <= MAX_THREADS);
    }
}
