//! Resolve properties of the primary item, never properties of thumbnails/alpha.
//!
//! avif-parse does not expose transformation or color properties. This small
//! adapter inspects only pitm/iprp; compressed data and item references stay in
//! the upstream demuxer. Unsupported essential properties fail closed.

#[path = "aperture.rs"]
mod aperture;
#[cfg(test)]
mod association_tests;
#[path = "boxes.rs"]
mod boxes;
#[cfg(test)]
mod display_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

use super::super::{DecodeLimits, DecodeResult, Orientation, RasterImage};
use aperture::Aperture;
use boxes::{BoxView, Reader, boxes, unique};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cicp {
    pub primaries: u16,
    pub transfer: u16,
    pub matrix: u16,
    pub full_range: bool,
}

#[derive(Debug)]
enum Transform {
    Orientation(Orientation),
    Aperture(Aperture),
}

#[derive(Debug, Default)]
pub(super) struct Metadata<'a> {
    pub icc: Option<&'a [u8]>,
    pub cicp: Option<Cicp>,
    spatial: Option<(u32, u32)>,
    transforms: Vec<Transform>,
}

impl Metadata<'_> {
    pub fn transform(
        self,
        mut image: RasterImage,
        limits: DecodeLimits,
        ignore_orientation: bool,
    ) -> DecodeResult<RasterImage> {
        if self
            .spatial
            .is_some_and(|size| size != (image.width, image.height))
        {
            return Err("AVIF ispe dimensions do not match decoded pixels".into());
        }
        for transform in self.transforms {
            image = match transform {
                Transform::Orientation(_) if ignore_orientation => image,
                Transform::Orientation(value) => value.apply(image, limits)?,
                Transform::Aperture(value) => value.apply(image, limits)?,
            };
        }
        Ok(image)
    }
}

pub(super) fn parse(bytes: &[u8]) -> DecodeResult<Metadata<'_>> {
    let root = boxes(bytes)?;
    let meta = unique(&root, b"meta")?.ok_or("AVIF has no item metadata")?;
    let mut reader = Reader(meta.data);
    if reader.full_box()? != (0, 0) {
        return Err("unsupported AVIF meta version or flags".into());
    }
    let children = boxes(reader.0)?;
    let primary = primary_item(&children)?;
    let iprp = unique(&children, b"iprp")?.ok_or("AVIF has no item properties")?;
    let properties = boxes(iprp.data)?;
    let ipco = unique(&properties, b"ipco")?.ok_or("AVIF has no property container")?;
    let mut associated = PrimaryProperties {
        primary,
        definitions: boxes(ipco.data)?,
        output: Metadata::default(),
        seen: false,
    };
    for association in properties.iter().filter(|value| &value.kind == b"ipma") {
        associated.apply_all(association.data)?;
    }
    if !associated.seen {
        return Err("AVIF primary item has no property associations".into());
    }
    Ok(associated.output)
}

fn primary_item(children: &[BoxView<'_>]) -> DecodeResult<u32> {
    let pitm = unique(children, b"pitm")?.ok_or("AVIF has no primary item")?;
    let mut reader = Reader(pitm.data);
    let (version, flags) = reader.full_box()?;
    if flags != 0 || version > 1 {
        return Err("unsupported AVIF primary item header".into());
    }
    let primary = item_id(&mut reader, version)?;
    reader.end()?;
    Ok(primary)
}

/// Item IDs are 16 bits wide in version 0 boxes and 32 bits in later ones.
fn item_id(reader: &mut Reader<'_>, version: u8) -> DecodeResult<u32> {
    Ok(if version == 0 {
        u32::from(reader.u16()?)
    } else {
        reader.u32()?
    })
}

/// Collects the properties that `ipma` boxes associate with the primary item.
struct PrimaryProperties<'a> {
    primary: u32,
    definitions: Vec<BoxView<'a>>,
    output: Metadata<'a>,
    seen: bool,
}

impl PrimaryProperties<'_> {
    fn apply_all(&mut self, association: &[u8]) -> DecodeResult<()> {
        let mut reader = Reader(association);
        let (version, flags) = reader.full_box()?;
        if version > 1 || flags & !1 != 0 {
            return Err("unsupported AVIF property association header".into());
        }
        let entries = reader.u32()?;
        if entries > 1024 {
            return Err("too many AVIF property association entries".into());
        }
        for _ in 0..entries {
            let item = item_id(&mut reader, version)?;
            let count = reader.u8()?;
            if item == self.primary {
                if self.seen {
                    return Err("duplicate AVIF primary item associations".into());
                }
                self.seen = true;
            }
            for _ in 0..count {
                let (index, essential) = property_index(&mut reader, flags & 1 != 0)?;
                self.apply(item, index, essential)?;
            }
        }
        reader.end()
    }

    fn apply(&mut self, item: u32, index: u16, essential: bool) -> DecodeResult<()> {
        if index == 0 {
            return Ok(());
        }
        let property = self
            .definitions
            .get(index as usize - 1)
            .ok_or("AVIF property index is out of range")?;
        if item == self.primary {
            apply_property(&mut self.output, property.kind, property.data, essential)?;
        }
        Ok(())
    }
}

/// A one-based property index, whose highest bit says that the property is essential.
fn property_index(reader: &mut Reader<'_>, wide: bool) -> DecodeResult<(u16, bool)> {
    let (raw, essential_mask) = if wide {
        (reader.u16()?, 0x8000)
    } else {
        (u16::from(reader.u8()?), 0x80)
    };
    Ok((raw & !essential_mask, raw & essential_mask != 0))
}

fn apply_property<'a>(
    output: &mut Metadata<'a>,
    kind: [u8; 4],
    bytes: &'a [u8],
    essential: bool,
) -> DecodeResult<()> {
    match &kind {
        b"ispe" => {
            let size = read_spatial(bytes)?;
            set_once(&mut output.spatial, size, "duplicate AVIF spatial property")?;
        }
        // HEIF irot is counter-clockwise in units of 90 degrees.
        b"irot" => output
            .transforms
            .push(orientation(bytes, &[1, 8, 3, 6]).ok_or("invalid AVIF rotation property")?),
        b"imir" => output
            .transforms
            .push(orientation(bytes, &[2, 4]).ok_or("invalid AVIF mirror property")?),
        b"clap" => output
            .transforms
            .push(Transform::Aperture(Aperture::parse(bytes)?)),
        b"colr" => apply_color(output, bytes, essential)?,
        b"pasp" => check_square_pixels(bytes)?,
        // Configuration, channel depths and content-light metadata are handled
        // by avif-parse/rav1d. Do not mistake them for display transforms.
        b"av1C" | b"pixi" | b"clli" | b"mdcv" | b"auxC" => (),
        _ if essential => {
            return Err(format!(
                "unsupported essential AVIF property {}",
                String::from_utf8_lossy(&kind)
            ));
        }
        _ => (),
    }
    Ok(())
}

fn set_once<T>(slot: &mut Option<T>, value: T, duplicate: &str) -> DecodeResult<()> {
    if slot.replace(value).is_some() {
        return Err(duplicate.into());
    }
    Ok(())
}

fn read_spatial(bytes: &[u8]) -> DecodeResult<(u32, u32)> {
    let mut reader = Reader(bytes);
    if reader.full_box()? != (0, 0) {
        return Err("invalid AVIF spatial property".into());
    }
    let size = (reader.u32()?, reader.u32()?);
    reader.end()?;
    Ok(size)
}

/// The Exif orientation that a one-byte property selects from `values`.
fn orientation(bytes: &[u8], values: &[u8]) -> Option<Transform> {
    let [index] = bytes else {
        return None;
    };
    let value = values.get(usize::from(*index))?;
    Some(Transform::Orientation(Orientation(*value)))
}

fn apply_color<'a>(
    output: &mut Metadata<'a>,
    bytes: &'a [u8],
    essential: bool,
) -> DecodeResult<()> {
    let mut reader = Reader(bytes);
    match reader.take(4)? {
        b"nclx" => {
            let value = read_cicp(reader)?;
            set_once(&mut output.cicp, value, "duplicate AVIF CICP property")?;
        }
        b"prof" | b"rICC" => {
            if reader.0.len() > 4 * 1024 * 1024 {
                return Err("AVIF ICC profile exceeds the metadata budget".into());
            }
            set_once(&mut output.icc, reader.0, "duplicate AVIF ICC property")?;
        }
        _ if essential => return Err("unsupported essential AVIF color property".into()),
        _ => (),
    }
    Ok(())
}

fn read_cicp(mut reader: Reader<'_>) -> DecodeResult<Cicp> {
    let value = Cicp {
        primaries: reader.u16()?,
        transfer: reader.u16()?,
        matrix: reader.u16()?,
        full_range: reader.u8()? & 0x80 != 0,
    };
    reader.end()?;
    Ok(value)
}

fn check_square_pixels(bytes: &[u8]) -> DecodeResult<()> {
    let mut reader = Reader(bytes);
    let horizontal = reader.u32()?;
    let vertical = reader.u32()?;
    reader.end()?;
    if horizontal == 0 || horizontal != vertical {
        return Err("non-square AVIF pixel aspect ratio is unsupported".into());
    }
    Ok(())
}
