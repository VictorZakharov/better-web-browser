//! Colour left in fully transparent pixels. It cannot be seen, but `getImageData` reports it.
//!
//! Composing a whole layer over a canvas removes it everywhere. A painter that changes only the
//! part under its shape has to do the same to give the same canvas.

/// Whether any fully transparent pixel has a colour.
pub(in crate::engine::script) fn hidden_rgb(bytes: &[u8]) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        // x86-64 guarantees SSE2. Each lane checks alpha==0 && RGB!=0;
        // unaligned byte views are legal and the tail stays scalar.
        use std::arch::x86_64::*;
        let mut chunks = bytes.chunks_exact(16);
        // SAFETY: SSE2 is baseline, loads cover exactly one complete chunk and
        // no vector pointer or reference escapes this synchronous predicate.
        let found = unsafe {
            let alpha = _mm_set1_epi32(0xff000000u32 as i32);
            let rgb = _mm_set1_epi32(0x00ffffff);
            let zero = _mm_setzero_si128();
            chunks.any(|chunk| {
                let pixels = _mm_loadu_si128(chunk.as_ptr().cast());
                let transparent = _mm_cmpeq_epi32(_mm_and_si128(pixels, alpha), zero);
                let black = _mm_cmpeq_epi32(_mm_and_si128(pixels, rgb), zero);
                _mm_movemask_epi8(_mm_andnot_si128(black, transparent)) != 0
            })
        };
        found || scalar(chunks.remainder())
    }
    #[cfg(not(target_arch = "x86_64"))]
    scalar(bytes)
}

fn scalar(bytes: &[u8]) -> bool {
    bytes
        .chunks_exact(4)
        .any(|p| p[3] == 0 && p[..3] != [0, 0, 0])
}

/// Blackens the fully transparent pixels of `area` that `clip`, one bit for each pixel of the
/// bitmap, lets a painter reach.
pub(super) fn clear(bitmap: &mut [u8], width: usize, area: [usize; 4], clip: Option<&[u8]>) {
    let [left, top, right, bottom] = area;
    if left >= right {
        return;
    }
    for (y, row) in (top..bottom).zip(bitmap.chunks_exact_mut(width * 4).skip(top)) {
        let row = &mut row[left * 4..right * 4];
        if !hidden_rgb(row) {
            continue;
        }
        for (x, pixel) in (left..right).zip(row.chunks_exact_mut(4)) {
            let index = y * width + x;
            if pixel[3] == 0 && clip.is_none_or(|bits| bits[index / 8] & (1 << (index % 8)) != 0) {
                pixel.fill(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vector_predicate_matches_scalar_for_offsets_alpha_channels_and_tails() {
        for offset in 0..16 {
            for length in 0..35 {
                for channel in 0..4 {
                    let mut backing = vec![0; offset + length * 4];
                    if length > 0 {
                        backing[offset + (length / 2) * 4 + channel] = 1;
                    }
                    let bytes = &backing[offset..];
                    assert_eq!(
                        hidden_rgb(bytes),
                        scalar(bytes),
                        "{offset}/{length}/{channel}"
                    );
                }
            }
        }
        assert!(!hidden_rgb(&[255, 0, 0, 1].repeat(64)));
        assert!(hidden_rgb(&[255, 0, 0, 0].repeat(64)));
    }
}
