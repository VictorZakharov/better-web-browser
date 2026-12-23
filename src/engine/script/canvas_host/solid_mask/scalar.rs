//! Scalar source-over oracle shared by Canvas painters and prepared coverage.
#[inline]
pub(crate) fn source_over(pixel: &mut [u8], color: [f64; 4], opacity: f64) {
    let source_alpha = color[3] / 255.0 * opacity;
    if source_alpha == 1.0 {
        // Fully covered opaque source-over replaces the backdrop. Keep the
        // same round() conversion as the scalar equation (including fractional
        // channels), without its redundant destination load/divisions.
        for channel in 0..3 {
            pixel[channel] = byte(color[channel]);
        }
        pixel[3] = 255;
        return;
    }
    let backdrop_weight = UNIT[usize::from(pixel[3])] * (1.0 - source_alpha);
    let output_alpha = source_alpha + backdrop_weight;
    if output_alpha == 0.0 {
        pixel.fill(0);
    } else if source_alpha != 0.0 {
        let source = [0, 1, 2].map(|channel| source_alpha * color[channel]);
        mix(pixel, source, backdrop_weight, output_alpha);
    }
}

/// Every byte divided by 255. Divisions are most of the cost of blending a pixel.
pub(super) static UNIT: [f64; 256] = {
    let mut values = [0.0; 256];
    let mut byte = 0;
    while byte < 256 {
        values[byte] = byte as f64 / 255.0;
        byte += 1;
    }
    values
};

/// Adds the weighted backdrop to a source that already has its weight, and divides by the
/// resulting alpha, which is not zero.
#[cfg(target_arch = "x86_64")]
#[inline]
pub(super) fn mix(pixel: &mut [u8], source: [f64; 3], backdrop_weight: f64, output_alpha: f64) {
    use std::arch::x86_64::*;
    let backdrop = [0, 1, 2].map(|channel| f64::from(pixel[channel]));
    // SAFETY: SSE2 is part of x86-64, and none of these touches memory. They do the arithmetic of
    // `mix_scalar` on two numbers at a time, with the same rounding.
    let bytes = unsafe {
        let round = |value: __m128d| {
            let whole = _mm_cvttpd_epi32(value);
            let rest = _mm_sub_pd(value, _mm_cvtepi32_pd(whole));
            let up = _mm_castpd_si128(_mm_cmpge_pd(rest, _mm_set1_pd(0.5)));
            // The low half of each mask is -1 where the value rounds up.
            _mm_sub_epi32(whole, _mm_shuffle_epi32::<0b1000>(up))
        };
        let weight = _mm_set1_pd(backdrop_weight);
        let first = _mm_add_pd(
            _mm_set_pd(source[1], source[0]),
            _mm_mul_pd(weight, _mm_set_pd(backdrop[1], backdrop[0])),
        );
        let last = _mm_add_sd(
            _mm_set_pd(output_alpha * 255.0, source[2]),
            _mm_mul_sd(weight, _mm_set_sd(backdrop[2])),
        );
        // An opaque backdrop stays opaque, and dividing by one changes nothing.
        let (first, last) = if output_alpha == 1.0 {
            (first, last)
        } else {
            (
                _mm_div_pd(first, _mm_set1_pd(output_alpha)),
                _mm_div_sd(last, _mm_set_sd(output_alpha)),
            )
        };
        let words = _mm_unpacklo_epi64(round(first), round(last));
        let words = _mm_packs_epi32(words, words);
        _mm_cvtsi128_si32(_mm_packus_epi16(words, words))
    };
    pixel[..4].copy_from_slice(&bytes.to_le_bytes());
}

#[cfg(not(target_arch = "x86_64"))]
#[inline]
pub(super) fn mix(pixel: &mut [u8], source: [f64; 3], backdrop_weight: f64, output_alpha: f64) {
    mix_scalar(pixel, source, backdrop_weight, output_alpha);
}

#[cfg(any(test, not(target_arch = "x86_64")))]
fn mix_scalar(pixel: &mut [u8], source: [f64; 3], backdrop_weight: f64, output_alpha: f64) {
    for channel in 0..3 {
        pixel[channel] =
            byte((source[channel] + backdrop_weight * f64::from(pixel[channel])) / output_alpha);
    }
    pixel[3] = byte(output_alpha * 255.0);
}

/// `value.round() as u8` for the values above, none of which is negative. Without SSE4.1 `round`
/// is a call into the C library, and it took a sixth of a filled rectangle's time.
#[inline]
pub(crate) fn byte(value: f64) -> u8 {
    let whole = value as i32;
    // The subtraction is exact, so a half still rounds up and anything below it down.
    (whole + i32::from(value - f64::from(whole) >= 0.5)).clamp(0, 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_rounded_like_the_library_does() {
        for step in 0..=256 * 64 {
            let value = f64::from(step) / 64.0;
            for value in [value, value.next_down().max(0.0), value.next_up()] {
                assert_eq!(byte(value), value.round() as u8, "{value}");
            }
        }
    }

    #[test]
    fn two_channels_at_a_time_give_the_bytes_of_one_at_a_time() {
        for backdrop_alpha in [0, 1, 77, 128, 254, 255] {
            for source_alpha in [1e-9, 0.002, 0.25, 0.5, 0.731, 0.9999] {
                let weight = f64::from(backdrop_alpha) / 255.0 * (1.0 - source_alpha);
                for backdrop in 0..=255u8 {
                    for channel in [0.0, 0.5, 63.7, 127.5, 254.5, 255.0] {
                        let source = [channel, 255.0 - channel, 91.0].map(|c| c * source_alpha);
                        let mut actual = [backdrop, 255 - backdrop, 7, backdrop_alpha];
                        let mut expected = actual;
                        mix(&mut actual, source, weight, source_alpha + weight);
                        mix_scalar(&mut expected, source, weight, source_alpha + weight);
                        assert_eq!(actual, expected);
                    }
                }
            }
        }
    }
}
