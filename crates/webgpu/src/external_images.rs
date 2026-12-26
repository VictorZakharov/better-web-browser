//! CPU conversion of decoded images to `copyExternalImageToTexture` formats.
//!
//! Sources arrive as straight-alpha sRGB RGBA8. The destination receives the
//! same encoded values, optionally in Display P3 and premultiplied; an `-srgb`
//! format stores identical bytes because its encoding round-trips.
//! <https://gpuweb.github.io/gpuweb/#dom-gpuqueue-copyexternalimagetotexture>
use crate::protocol::textures::ExternalImage;
use half::f16;
use wgpu_types::TextureFormat;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Unorm8(u8),
    Bgra8,
    Unorm16(u8),
    Float16(u8),
    Float32(u8),
    Rgb10a2,
    Rg11b10,
}

impl Format {
    pub(crate) fn of(format: TextureFormat) -> Option<Self> {
        Some(match format {
            TextureFormat::R8Unorm => Self::Unorm8(1),
            TextureFormat::Rg8Unorm => Self::Unorm8(2),
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => Self::Unorm8(4),
            TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb => Self::Bgra8,
            TextureFormat::R16Unorm => Self::Unorm16(1),
            TextureFormat::Rg16Unorm => Self::Unorm16(2),
            TextureFormat::Rgba16Unorm => Self::Unorm16(4),
            TextureFormat::R16Float => Self::Float16(1),
            TextureFormat::Rg16Float => Self::Float16(2),
            TextureFormat::Rgba16Float => Self::Float16(4),
            TextureFormat::R32Float => Self::Float32(1),
            TextureFormat::Rg32Float => Self::Float32(2),
            TextureFormat::Rgba32Float => Self::Float32(4),
            TextureFormat::Rgb10a2Unorm => Self::Rgb10a2,
            TextureFormat::Rg11b10Ufloat => Self::Rg11b10,
            _ => return None,
        })
    }

    fn texel_bytes(self) -> usize {
        match self {
            Self::Unorm8(channels) => usize::from(channels),
            Self::Unorm16(channels) | Self::Float16(channels) => usize::from(channels) * 2,
            Self::Float32(channels) => usize::from(channels) * 4,
            Self::Bgra8 | Self::Rgb10a2 | Self::Rg11b10 => 4,
        }
    }

    fn write(self, color: [f32; 4], out: &mut Vec<u8>) {
        let unorm = |value: f32, max: f32| (value.clamp(0.0, 1.0) * max).round() as u32;
        match self {
            Self::Unorm8(channels) => out.extend(
                color[..usize::from(channels)]
                    .iter()
                    .map(|value| unorm(*value, 255.0) as u8),
            ),
            Self::Bgra8 => {
                out.extend([2, 1, 0, 3].map(|channel: usize| unorm(color[channel], 255.0) as u8))
            }
            Self::Unorm16(channels) => {
                for value in &color[..usize::from(channels)] {
                    out.extend((unorm(*value, 65535.0) as u16).to_le_bytes());
                }
            }
            Self::Float16(channels) => {
                for value in &color[..usize::from(channels)] {
                    out.extend(f16::from_f32(*value).to_le_bytes());
                }
            }
            Self::Float32(channels) => {
                for value in &color[..usize::from(channels)] {
                    out.extend(value.to_le_bytes());
                }
            }
            Self::Rgb10a2 => {
                let [r, g, b] = [0, 1, 2].map(|channel: usize| unorm(color[channel], 1023.0));
                out.extend((r | g << 10 | b << 20 | unorm(color[3], 3.0) << 30).to_le_bytes());
            }
            Self::Rg11b10 => {
                let packed = small_float(color[0], 6)
                    | small_float(color[1], 6) << 11
                    | small_float(color[2], 5) << 22;
                out.extend(packed.to_le_bytes());
            }
        }
    }
}

/// Unsigned 5-bit-exponent float with `mantissa` bits, as in rg11b10ufloat.
fn small_float(value: f32, mantissa: u32) -> u32 {
    // Binary16 shares the exponent layout and has more mantissa bits.
    let bits = u32::from(f16::from_f32(value.max(0.0)).to_bits());
    let shift = 10 - mantissa;
    (bits + (1 << (shift - 1))
        - u32::from(bits >> shift & 1 == 0 && bits & ((1 << shift) - 1) == 1 << (shift - 1)))
        >> shift
}

pub(crate) fn premultiply(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        if alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
    }
}

fn decode(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

/// CSS Color 4 linear sRGB to linear Display P3; both share the sRGB curve.
fn to_display_p3(color: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = color.map(decode);
    [
        0.822_461_97 * r + 0.177_538_03 * g,
        0.033_194_2 * r + 0.966_805_8 * g,
        0.017_082_63 * r + 0.072_397_44 * g + 0.910_519_93 * b,
    ]
    .map(encode)
}

fn convert_row(desc: &ExternalImage, source: &[u8], format: Format, out: &mut Vec<u8>) {
    for pixel in source.chunks_exact(4) {
        let [r, g, b, a] = [0, 1, 2, 3].map(|channel: usize| f32::from(pixel[channel]) / 255.0);
        let mut color = [r, g, b];
        if desc.display_p3 {
            color = to_display_p3(color);
        }
        if desc.premultiplied_alpha {
            color = color.map(|channel| channel * a);
        }
        format.write([color[0], color[1], color[2], a], out);
    }
}

/// Returns tightly packed destination rows and their stride.
pub(crate) fn convert(
    desc: &ExternalImage,
    pixels: &[u8],
    format: Format,
) -> Result<(Vec<u8>, u32), String> {
    let [width, height, layers] = desc.size;
    let [x, y] = desc.source_origin;
    let source_row = desc.source_width as usize * 4;
    if pixels.len() != source_row * desc.source_height as usize
        || u64::from(x) + u64::from(width) > u64::from(desc.source_width)
        || u64::from(y) + u64::from(height) > u64::from(desc.source_height)
        || layers > 1
    {
        return Err("external image copy exceeds its source".into());
    }
    let row_bytes = width as usize * format.texel_bytes();
    let mut out = Vec::new();
    out.try_reserve_exact(row_bytes * height as usize * layers as usize)
        .map_err(|error| error.to_string())?;
    // Decoded photos usually go to rgba8 unchanged; copy those rows whole.
    let verbatim = format == Format::Unorm8(4) && !desc.display_p3;
    for row in 0..(height * layers) as usize {
        // Flipping reverses the copied rows; the origin still counts from the
        // top of the source.
        let row = y as usize
            + if desc.flip_y {
                height as usize - 1 - row
            } else {
                row
            };
        let start = row * source_row + x as usize * 4;
        let source = &pixels[start..start + width as usize * 4];
        if !verbatim {
            convert_row(desc, source, format, &mut out);
            continue;
        }
        let written = out.len();
        out.extend_from_slice(source);
        if desc.premultiplied_alpha {
            premultiply(&mut out[written..]);
        }
    }
    let stride = u32::try_from(row_bytes).map_err(|error| error.to_string())?;
    Ok((out, stride))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(json: &str) -> ExternalImage {
        serde_json::from_str(json).unwrap()
    }

    const PIXELS: [u8; 16] = [
        255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 10, 20, 30, 255,
    ];

    #[test]
    fn flip_origin_and_premultiplication_apply_before_the_copy() {
        let desc = desc(
            r#"{"device":1,"sourceWidth":2,"sourceHeight":2,"sourceOrigin":[1,0],"flipY":true,
            "destination":{"texture":2,"aspect":"all"},"premultipliedAlpha":true,"size":[1,2,1]}"#,
        );
        let (bytes, stride) = convert(&desc, &PIXELS, Format::Unorm8(4)).unwrap();
        assert_eq!((stride, bytes), (4, vec![10, 20, 30, 255, 0, 128, 0, 128]));
        let (bytes, _) = convert(&desc, &PIXELS, Format::Bgra8).unwrap();
        assert_eq!(bytes[..4], [30, 20, 10, 255]);
    }

    #[test]
    fn copies_outside_the_source_are_refused() {
        let desc = desc(
            r#"{"device":1,"sourceWidth":2,"sourceHeight":2,"sourceOrigin":[1,0],
            "destination":{"texture":2,"aspect":"all"},"size":[2,1,1]}"#,
        );
        assert!(convert(&desc, &PIXELS, Format::Unorm8(4)).is_err());
        assert!(convert(&desc, &PIXELS[..8], Format::Unorm8(4)).is_err());
    }

    #[test]
    fn packed_and_float_formats_encode_known_values() {
        let mut out = Vec::new();
        Format::Rgb10a2.write([1.0, 0.0, 1.0, 1.0], &mut out);
        assert_eq!(
            u32::from_le_bytes(out[..4].try_into().unwrap()),
            0xfff0_03ff
        );
        out.clear();
        Format::Rg11b10.write([1.0, 0.5, 1.0, 1.0], &mut out);
        assert_eq!(
            u32::from_le_bytes(out[..4].try_into().unwrap()),
            0x3c0 | 0x380 << 11 | 0x1e0 << 22
        );
        out.clear();
        Format::Float16(2).write([1.0, 0.5, 0.0, 0.0], &mut out);
        assert_eq!(out, [0x00, 0x3c, 0x00, 0x38]);
    }

    #[test]
    fn display_p3_keeps_neutrals_and_narrows_red() {
        let grey = to_display_p3([0.5; 3]);
        assert!(grey.iter().all(|channel| (channel - 0.5).abs() < 1e-3));
        let red = to_display_p3([1.0, 0.0, 0.0]);
        assert!((red[0] - 0.9175).abs() < 1e-3 && red[1] > 0.19 && red[2] > 0.13);
    }
}
