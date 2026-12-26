//! NV12 pictures of the size that goes over the network.

/// The largest size with the shape of `size` that a receiver takes.
pub(super) fn fit((width, height): (u32, u32), scale_down: f64, maximum_pixels: u32) -> (u32, u32) {
    let pixels = f64::from(width) * f64::from(height) / (scale_down * scale_down);
    let excess = (pixels / f64::from(maximum_pixels)).sqrt().max(1.0);
    let shrink = |side: u32| {
        let side = (f64::from(side) / scale_down / excess) as u32 & !1;
        // Windows encodes nothing smaller.
        side.max(64)
    };
    (shrink(width), shrink(height))
}

pub(super) fn black(width: u32, height: u32) -> Vec<u8> {
    let pixels = (width * height) as usize;
    let mut nv12 = vec![16; pixels];
    nv12.resize(pixels * 3 / 2, 128);
    nv12
}

/// Copies a picture without its padding, in another size if need be. Each new pixel is the mean
/// of the ones it covers, so that small text stays legible.
pub(super) fn scale(
    source: &[u8],
    (width, height): (u32, u32),
    stride: u32,
    (new_width, new_height): (u32, u32),
) -> Option<Vec<u8>> {
    let [width, height, stride, new_width, new_height] =
        [width, height, stride, new_width, new_height].map(|side| side as usize);
    if width == 0 || height == 0 || stride < width || source.len() < stride * height * 3 / 2 {
        return None;
    }
    let (brightness, color) = source.split_at(stride * height);
    let mut scaled = Vec::with_capacity(new_width * new_height * 3 / 2);
    plane::<1>(
        brightness,
        (width, height),
        stride,
        (new_width, new_height),
        &mut scaled,
    );
    plane::<2>(
        color,
        (width / 2, height / 2),
        stride,
        (new_width / 2, new_height / 2),
        &mut scaled,
    );
    Some(scaled)
}

/// `N` values make up a pixel.
fn plane<const N: usize>(
    source: &[u8],
    (width, height): (usize, usize),
    stride: usize,
    (new_width, new_height): (usize, usize),
    scaled: &mut Vec<u8>,
) {
    if (width, height) == (new_width, new_height) {
        for row in source.chunks(stride).take(height) {
            scaled.extend_from_slice(&row[..width * N]);
        }
        return;
    }
    let range = |index: usize, side: usize, new_side: usize| {
        let start = (index * side / new_side).min(side - 1);
        start
            ..((index + 1) * side)
                .div_ceil(new_side)
                .clamp(start + 1, side)
    };
    let columns: Vec<_> = (0..new_width).map(|x| range(x, width, new_width)).collect();
    for y in 0..new_height {
        let rows = range(y, height, new_height);
        for columns in &columns {
            let count = (rows.len() * columns.len()) as u32;
            let mut sums = [0_u32; N];
            for row in rows.clone() {
                let row = &source[row * stride..];
                for pixel in row[columns.start * N..columns.end * N].chunks_exact(N) {
                    for (sum, value) in sums.iter_mut().zip(pixel) {
                        *sum += u32::from(*value);
                    }
                }
            }
            scaled.extend(sums.map(|sum| ((sum + count / 2) / count) as u8));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_fit_the_receiver_and_keep_their_shape() {
        assert_eq!(fit((1920, 1080), 1.0, 8_160 * 256), (1920, 1080));
        assert_eq!(fit((1920, 1080), 1.0, 3_600 * 256), (1280, 720));
        assert_eq!(fit((640, 480), 2.0, 3_600 * 256), (320, 240));
        assert_eq!(fit((20, 20), 1.0, 3_600 * 256), (64, 64));
    }

    #[test]
    fn scaling_drops_padding_and_averages() {
        // Four by four pixels in rows of six.
        let mut source = Vec::new();
        for value in [10, 30, 50, 70] {
            source.extend([value, value, value + 100, value + 100, 0, 0]);
        }
        source.extend([1, 2, 3, 4, 0, 0, 5, 6, 7, 8, 0, 0]);
        let same = scale(&source, (4, 4), 6, (4, 4)).unwrap();
        assert_eq!(same[..8], [10, 10, 110, 110, 30, 30, 130, 130]);
        assert_eq!(same[16..], [1, 2, 3, 4, 5, 6, 7, 8]);
        let half = scale(&source, (4, 4), 6, (2, 2)).unwrap();
        assert_eq!(half, [20, 120, 60, 160, 4, 5]);
        assert_eq!(scale(&source, (4, 4), 6, (8, 8)).unwrap().len(), 96);
        assert!(scale(&source[1..], (4, 4), 6, (4, 4)).is_none());
    }
}
