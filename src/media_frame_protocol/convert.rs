//! Turns decoded NV12 pictures into the BGRA pixels that are painted.
//!
//! A 1080p stream leaves less than 17 ms for all the work on one frame, so whole rows are
//! converted with vector instructions and the pixels are written where they stay.
use super::{MediaFrameError, MediaVideoFrameMetadata};
use crate::engine::DecodedImage;
use crate::limits::MAX_MEDIA_DECODED_FRAME_BYTES;
use std::sync::Arc;

pub(crate) fn nv12_to_bgra(
    metadata: MediaVideoFrameMetadata,
    nv12: &[u8],
) -> Result<DecodedImage, MediaFrameError> {
    metadata.validate()?;
    if nv12.len() as u64 != metadata.data_length {
        return Err(MediaFrameError::InvalidLength(nv12.len() as u64));
    }
    let pixel_count = u64::from(metadata.width)
        .checked_mul(u64::from(metadata.height))
        .ok_or(MediaFrameError::InvalidDimensions)?;
    let bgra_length = pixel_count
        .checked_mul(4)
        .ok_or(MediaFrameError::InvalidLength(metadata.data_length))?;
    if bgra_length > MAX_MEDIA_DECODED_FRAME_BYTES as u64 {
        return Err(MediaFrameError::InvalidLength(bgra_length));
    }
    let width = metadata.width as usize;
    let stride = metadata.stride as usize;
    let (luma, chroma) = nv12.split_at(stride * metadata.storage_height()? as usize);
    let mut bgra: Arc<[u8]> = std::iter::repeat_n(0, bgra_length as usize).collect();
    let pixels = Arc::get_mut(&mut bgra).expect("new pixels have one owner");
    for (y, row) in pixels.chunks_exact_mut(width * 4).enumerate() {
        convert_row(
            &luma[y * stride..][..width],
            &chroma[y / 2 * stride..][..width],
            row,
        );
    }
    Ok(DecodedImage {
        width: metadata.width,
        height: metadata.height,
        bgra,
    })
}

/// `chroma` has one U and one V for each two pixels.
fn convert_row(luma: &[u8], chroma: &[u8], bgra: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    let done = sse2::convert_blocks(luma, chroma, bgra);
    #[cfg(not(target_arch = "x86_64"))]
    let done = 0;
    convert_pairs(&luma[done..], &chroma[done..], &mut bgra[done * 4..]);
}

/// BT.601 limited range, with weights in 1/256.
fn convert_pairs(luma: &[u8], chroma: &[u8], bgra: &mut [u8]) {
    let pairs = luma.chunks_exact(2).zip(chroma.chunks_exact(2));
    for ((luma, chroma), output) in pairs.zip(bgra.chunks_exact_mut(8)) {
        let u = i32::from(chroma[0]) - 128;
        let v = i32::from(chroma[1]) - 128;
        for (&luma, pixel) in luma.iter().zip(output.chunks_exact_mut(4)) {
            let y = 298 * (i32::from(luma) - 16).max(0) + 128;
            pixel.copy_from_slice(&[
                clamp((y + 516 * u) >> 8),
                clamp((y - 100 * u - 208 * v) >> 8),
                clamp((y + 409 * v) >> 8),
                255,
            ]);
        }
    }
}

fn clamp(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

#[cfg(target_arch = "x86_64")]
mod sse2 {
    use std::arch::x86_64::*;

    /// Pixels converted at a time.
    const BLOCK: usize = 16;

    /// Converts whole blocks exactly as `convert_pairs` does, and returns how many pixels.
    pub(super) fn convert_blocks(luma: &[u8], chroma: &[u8], bgra: &mut [u8]) -> usize {
        let blocks = luma
            .chunks_exact(BLOCK)
            .zip(chroma.chunks_exact(BLOCK))
            .zip(bgra.chunks_exact_mut(BLOCK * 4));
        let mut done = 0;
        for ((luma, chroma), output) in blocks {
            // SAFETY: SSE2 is part of x86-64. The chunks hold one 16-byte load each and four
            // 16-byte stores, and these loads and stores need no alignment.
            unsafe {
                let luma = _mm_loadu_si128(luma.as_ptr().cast());
                let chroma = _mm_loadu_si128(chroma.as_ptr().cast());
                let output = output.as_mut_ptr().cast::<__m128i>();
                for (index, pixels) in block(luma, chroma).into_iter().enumerate() {
                    _mm_storeu_si128(output.add(index), pixels);
                }
            }
            done += BLOCK;
        }
        done
    }

    #[target_feature(enable = "sse2")]
    fn block(luma: __m128i, chroma: __m128i) -> [__m128i; 4] {
        let zero = _mm_setzero_si128();
        let middle = _mm_set1_epi16(128);
        let luma = _mm_subs_epu8(luma, _mm_set1_epi8(16));
        let u = _mm_sub_epi16(_mm_and_si128(chroma, _mm_set1_epi16(255)), middle);
        let v = _mm_sub_epi16(_mm_srli_epi16::<8>(chroma), middle);
        let [low_b, low_g, low_r] = eight_pixels(
            _mm_unpacklo_epi8(luma, zero),
            _mm_unpacklo_epi16(u, u),
            _mm_unpacklo_epi16(v, v),
        );
        let [high_b, high_g, high_r] = eight_pixels(
            _mm_unpackhi_epi8(luma, zero),
            _mm_unpackhi_epi16(u, u),
            _mm_unpackhi_epi16(v, v),
        );
        let blue = _mm_packus_epi16(low_b, high_b);
        let green = _mm_packus_epi16(low_g, high_g);
        let red = _mm_packus_epi16(low_r, high_r);
        let opaque = _mm_set1_epi8(-1);
        let (low_bg, high_bg) = (
            _mm_unpacklo_epi8(blue, green),
            _mm_unpackhi_epi8(blue, green),
        );
        let (low_ra, high_ra) = (
            _mm_unpacklo_epi8(red, opaque),
            _mm_unpackhi_epi8(red, opaque),
        );
        [
            _mm_unpacklo_epi16(low_bg, low_ra),
            _mm_unpackhi_epi16(low_bg, low_ra),
            _mm_unpacklo_epi16(high_bg, high_ra),
            _mm_unpackhi_epi16(high_bg, high_ra),
        ]
    }

    /// Blue, green and red of eight pixels, not yet limited to 0-255.
    #[target_feature(enable = "sse2")]
    fn eight_pixels(y: __m128i, u: __m128i, v: __m128i) -> [__m128i; 3] {
        let one = _mm_set1_epi16(1);
        [
            weigh((y, u), (298, 516), (one, one), (128, 0)),
            weigh((y, u), (298, -100), (v, one), (-208, 128)),
            weigh((y, v), (298, 409), (one, one), (128, 0)),
        ]
    }

    /// `(a.0 * weight + a.1 * weight + b.0 * weight + b.1 * weight) / 256` for eight values.
    #[target_feature(enable = "sse2")]
    fn weigh(
        a: (__m128i, __m128i),
        a_weights: (i16, i16),
        b: (__m128i, __m128i),
        b_weights: (i16, i16),
    ) -> __m128i {
        let pair = |(first, second): (i16, i16)| {
            _mm_unpacklo_epi16(_mm_set1_epi16(first), _mm_set1_epi16(second))
        };
        let (a_weights, b_weights) = (pair(a_weights), pair(b_weights));
        let low = _mm_add_epi32(
            _mm_madd_epi16(_mm_unpacklo_epi16(a.0, a.1), a_weights),
            _mm_madd_epi16(_mm_unpacklo_epi16(b.0, b.1), b_weights),
        );
        let high = _mm_add_epi32(
            _mm_madd_epi16(_mm_unpackhi_epi16(a.0, a.1), a_weights),
            _mm_madd_epi16(_mm_unpackhi_epi16(b.0, b.1), b_weights),
        );
        _mm_packs_epi32(_mm_srai_epi32::<8>(low), _mm_srai_epi32::<8>(high))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every luma value with a spread of U and V, past both ends of the limited range.
    #[test]
    fn whole_blocks_match_the_pixel_by_pixel_conversion() {
        let luma = (0..=255).collect::<Vec<u8>>();
        for u in (0..=255_u8).step_by(5) {
            for v in (0..=255_u8).step_by(5) {
                let chroma = [u, v].repeat(128);
                let mut whole = vec![0; 1024];
                let mut pairs = vec![0; 1024];
                convert_row(&luma, &chroma, &mut whole);
                convert_pairs(&luma, &chroma, &mut pairs);
                assert_eq!(whole, pairs, "u {u} v {v}");
            }
        }
    }

    #[test]
    fn a_row_that_is_not_a_whole_number_of_blocks_is_complete() {
        let luma = (100..122).collect::<Vec<u8>>();
        let chroma = (90..112).collect::<Vec<u8>>();
        let mut whole = vec![0; 88];
        let mut pairs = vec![0; 88];
        convert_row(&luma, &chroma, &mut whole);
        convert_pairs(&luma, &chroma, &mut pairs);
        assert_eq!(whole, pairs);
    }
}
