//! Bilinear filtering interpolates premultiplied color, then unpremultiplies.
//! Sampling clamps to the original image edge, not an artificial crop edge.
pub(in crate::engine::script::canvas_host) fn pixel(
    source: &[u8],
    width: u32,
    height: u32,
    x: f64,
    y: f64,
    smooth: bool,
) -> [f64; 4] {
    let texels = Texels {
        pixels: source,
        size: [width, height],
        kept: [0, 0, width, height],
    };
    texels.sample(x, y, smooth)
}

/// The part of an image that a draw can sample, addressed as the whole image.
#[derive(Clone, Copy)]
pub(super) struct Texels<'a> {
    pub pixels: &'a [u8],
    /// The whole image's width and height.
    pub size: [u32; 2],
    /// The left, top, right and bottom of the part in `pixels`.
    pub kept: [u32; 4],
}

impl Texels<'_> {
    /// Where the texel's bytes start. It must be in the kept part.
    pub fn offset(&self, column: usize, row: usize) -> usize {
        let [left, top, right, _] = self.kept.map(|edge| edge as usize);
        ((row - top) * (right - left) + column - left) * 4
    }

    pub fn sample(&self, x: f64, y: f64, smooth: bool) -> [f64; 4] {
        sample(self, x, y, smooth)
    }
}

fn sample(texels: &Texels, x: f64, y: f64, smooth: bool) -> [f64; 4] {
    let source = texels.pixels;
    let [width, height] = texels.size;
    let offset = |column: f64, row: f64| {
        let column = column.clamp(0.0, f64::from(width - 1)) as usize;
        let row = row.clamp(0.0, f64::from(height - 1)) as usize;
        texels.offset(column, row)
    };
    if !smooth {
        // JS Math.round chooses the larger integer at a half-way point.
        let start = offset((x + 0.5).floor(), (y + 0.5).floor());
        return std::array::from_fn(|channel| f64::from(source[start + channel]));
    }
    let left = x.floor();
    let top = y.floor();
    let fx = x - left;
    let fy = y - top;
    let samples = [
        (left, top, (1.0 - fx) * (1.0 - fy)),
        (left + 1.0, top, fx * (1.0 - fy)),
        (left, top + 1.0, (1.0 - fx) * fy),
        (left + 1.0, top + 1.0, fx * fy),
    ];
    let mut alpha = 0.0;
    let mut channels = [0.0; 3];
    for (column, row, weight) in samples {
        let start = offset(column, row);
        let sample_alpha = f64::from(source[start + 3]) * weight;
        alpha += sample_alpha;
        for channel in 0..3 {
            channels[channel] += f64::from(source[start + channel]) * sample_alpha;
        }
    }
    if alpha == 0.0 {
        [0.0; 4]
    } else {
        [
            channels[0] / alpha,
            channels[1] / alpha,
            channels[2] / alpha,
            alpha,
        ]
    }
}
