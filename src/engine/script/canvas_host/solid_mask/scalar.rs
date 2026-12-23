//! Scalar source-over oracle shared by Canvas painters and prepared coverage.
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
    let backdrop_weight = f64::from(pixel[3]) / 255.0 * (1.0 - source_alpha);
    let output_alpha = source_alpha + backdrop_weight;
    if output_alpha == 0.0 {
        pixel.fill(0);
    } else if source_alpha != 0.0 {
        for channel in 0..3 {
            pixel[channel] = byte(
                (source_alpha * color[channel] + backdrop_weight * f64::from(pixel[channel]))
                    / output_alpha,
            );
        }
        pixel[3] = byte(output_alpha * 255.0);
    }
}

/// `value.round() as u8` for the values above, none of which is negative. Without SSE4.1 `round`
/// is a call into the C library, and it took a sixth of a filled rectangle's time.
#[inline]
pub(crate) fn byte(value: f64) -> u8 {
    let whole = value as i32;
    // The subtraction is exact, so a half still rounds up and anything below it down.
    (whole + i32::from(value - f64::from(whole) >= 0.5)).clamp(0, 255) as u8
}

#[test]
fn bytes_are_rounded_like_the_library_does() {
    for step in 0..=256 * 64 {
        let value = f64::from(step) / 64.0;
        for value in [value, value.next_down().max(0.0), value.next_up()] {
            assert_eq!(byte(value), value.round() as u8, "{value}");
        }
    }
}
