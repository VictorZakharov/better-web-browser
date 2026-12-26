//! Fits a captured picture into the size that crosses the process boundary, as NV12.

pub(super) const MAX_WIDTH: u32 = 1920;
pub(super) const MAX_HEIGHT: u32 = 1080;

pub(super) struct Picture {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) nv12: Vec<u8>,
}

/// The largest even size within the limits that keeps the shape of `width` by `height`.
fn fitted(width: u32, height: u32) -> (u32, u32) {
    let scale = (f64::from(MAX_WIDTH) / f64::from(width))
        .min(f64::from(MAX_HEIGHT) / f64::from(height))
        .min(1.0);
    let even = |length: u32, limit: u32| {
        let scaled = (f64::from(length) * scale).round() as u32;
        (scaled & !1).clamp(2, limit)
    };
    (even(width, MAX_WIDTH), even(height, MAX_HEIGHT))
}

/// Each output pixel is the mean of the pixels it covers, so that small text stays readable.
/// `bgra` holds `height` rows that start `pitch` bytes apart.
pub(super) fn convert(bgra: &[u8], pitch: usize, width: u32, height: u32) -> Option<Picture> {
    let row_bytes = width as usize * 4;
    if width == 0
        || height == 0
        || pitch < row_bytes
        || bgra.len() < pitch.checked_mul(height as usize - 1)? + row_bytes
    {
        return None;
    }
    let (out_width, out_height) = fitted(width, height);
    let columns: Vec<(usize, usize)> = (0..out_width)
        .map(|column| covered(column, out_width, width))
        .collect();
    let (out_columns, out_rows) = (out_width as usize, out_height as usize);
    let mut nv12 = vec![0; out_columns * out_rows * 3 / 2];
    let (luma, chroma) = nv12.split_at_mut(out_columns * out_rows);
    let mut sums = vec![[0_u32; 3]; out_columns];
    // The colour of each pair of columns, over a pair of rows.
    let mut pairs = vec![[0_u32; 3]; out_columns / 2];
    for row in 0..out_rows {
        let (first, last) = covered(row as u32, out_height, height);
        sums.fill([0; 3]);
        for source in first..last {
            let line = &bgra[source * pitch..source * pitch + row_bytes];
            for (sum, &(start, end)) in sums.iter_mut().zip(&columns) {
                for pixel in line[start * 4..end * 4].chunks_exact(4) {
                    sum[0] += u32::from(pixel[0]);
                    sum[1] += u32::from(pixel[1]);
                    sum[2] += u32::from(pixel[2]);
                }
            }
        }
        let line = &mut luma[row * out_columns..(row + 1) * out_columns];
        for (column, sum) in sums.iter().enumerate() {
            let count = ((last - first) * (columns[column].1 - columns[column].0)) as u32;
            let [blue, green, red] = sum.map(|total| (total + count / 2) / count);
            line[column] = (((66 * red + 129 * green + 25 * blue + 128) >> 8) + 16) as u8;
            let pair = &mut pairs[column / 2];
            pair[0] += blue;
            pair[1] += green;
            pair[2] += red;
        }
        if row % 2 == 1 {
            let line = &mut chroma[row / 2 * out_columns..(row / 2 + 1) * out_columns];
            for (output, pair) in line.chunks_exact_mut(2).zip(&mut pairs) {
                let [blue, green, red] = std::mem::take(pair).map(|total| total.div_ceil(4) as i32);
                output[0] = (((-38 * red - 74 * green + 112 * blue + 128) >> 8) + 128) as u8;
                output[1] = (((112 * red - 94 * green - 18 * blue + 128) >> 8) + 128) as u8;
            }
        }
    }
    Some(Picture {
        width: out_width,
        height: out_height,
        nv12,
    })
}

/// The pixels of `size` that pixel `index` of `parts` covers, at least one.
fn covered(index: u32, parts: u32, size: u32) -> (usize, usize) {
    let edge = |index: u32| (u64::from(index) * u64::from(size) / u64::from(parts)) as usize;
    let start = edge(index).min(size as usize - 1);
    (start, edge(index + 1).max(start + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, padding: usize, pixel: [u8; 4]) -> (Vec<u8>, usize) {
        let mut row = pixel.repeat(width as usize);
        row.extend(std::iter::repeat_n(0xee, padding));
        (row.repeat(height as usize), width as usize * 4 + padding)
    }

    #[test]
    fn sizes_fit_without_changing_shape_and_are_even() {
        assert_eq!(fitted(3840, 2160), (1920, 1080));
        assert_eq!(fitted(1280, 720), (1280, 720));
        assert_eq!(fitted(3440, 1440), (1920, 804));
        assert_eq!(fitted(1081, 1921), (608, 1080));
        assert_eq!(fitted(1, 1), (2, 2));
        assert_eq!(fitted(100_000, 1), (1920, 2));
    }

    #[test]
    fn colors_survive_scaling_and_row_padding() {
        for (pixel, expected) in [
            ([255, 255, 255, 255], [235, 128, 128]),
            ([0, 0, 0, 0], [16, 128, 128]),
            ([0, 0, 255, 255], [82, 90, 240]),
        ] {
            for (width, height) in [(2, 2), (3, 5), (2560, 1440)] {
                let (bgra, pitch) = solid(width, height, 12, pixel);
                let picture = convert(&bgra, pitch, width, height).unwrap();
                let pixels = (picture.width * picture.height) as usize;
                assert_eq!(picture.nv12.len(), pixels * 3 / 2);
                assert_eq!(picture.nv12[0], expected[0]);
                assert_eq!(picture.nv12[pixels - 1], expected[0]);
                assert_eq!(picture.nv12[pixels..pixels + 2], expected[1..]);
            }
        }
    }

    #[test]
    fn every_source_pixel_counts_once() {
        // Black and white columns, halved: each output pixel is their mean.
        let row: Vec<u8> = (0..3840)
            .flat_map(|x| [if x % 2 == 0 { 0 } else { 255 }; 4])
            .collect();
        let picture = convert(&row.repeat(2160), 3840 * 4, 3840, 2160).unwrap();
        assert!(picture.nv12[..1920 * 1080].iter().all(|luma| *luma == 126));
    }

    #[test]
    fn short_buffers_are_refused() {
        assert!(convert(&[0; 15], 8, 2, 2).is_none());
        assert!(convert(&[0; 16], 4, 2, 2).is_none());
        assert!(convert(&[], 0, 0, 2).is_none());
    }
}
