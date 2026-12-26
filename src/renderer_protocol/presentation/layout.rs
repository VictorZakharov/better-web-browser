use super::super::wire::{WireReader, WireWriter};
use super::*;
use crate::engine::css::Color;
use crate::engine::dom::NodeId;
use crate::engine::{
    ControlKind, ControlSpec, DisplayItem, FontSpec, FormSpec, PositionedGlyph, RectF, SelectOption,
};
use crate::limits::{
    MAX_DOM_NODES, MAX_PRESENTATION_COORDINATE, MAX_RENDERED_TEXT_BYTES, MAX_URL_BYTES,
};

pub(super) mod affine;
mod controls;
pub(super) mod groups;
mod items;
pub(super) mod motion;
mod splice;
pub(super) mod sticky;
mod values;
use controls::{decode_control, decode_form, encode_control, encode_form};
use groups::validate_display_groups;
use items::{decode_item, encode_item};
pub use splice::ItemBase;
use values::*;

const MAX_CONTROL_OPTIONS: usize = 10_000;
const MAX_FORM_FIELDS: usize = 10_000;
const MAX_FAMILY_BYTES: usize = 1024;
const MAX_CONTROL_TEXT_BYTES: usize = 64 * 1024;
const MAX_GLYPHS_PER_TEXT_ITEM: usize = 65_536;

pub(super) fn encode_layout(
    writer: &mut WireWriter,
    layout: &PresentedLayout,
    base: Option<ItemBase<'_>>,
) -> Result<(), ProtocolError> {
    validate_display_groups(&layout.items)?;
    writer.f32(layout.content_height);
    encode_color(writer, layout.background);
    splice::encode_items(writer, &layout.items, base)?;
    writer.u32(layout.forms.len() as u32);
    for form in &layout.forms {
        encode_form(writer, form)?;
    }
    sticky::encode(writer, &layout.sticky_layers, layout.items.len())?;
    Ok(())
}

pub(super) fn decode_layout(
    reader: &mut WireReader<'_>,
    base: Option<ItemBase<'_>>,
) -> Result<PresentedLayout, ProtocolError> {
    let content_height = extent(reader, "content height")?;
    let background = decode_color(reader)?;
    let items = splice::decode_items(reader, base)?;
    let item_count = items.len();
    validate_display_groups(&items)?;
    let form_count = reader.count(MAX_DOM_NODES, "forms")?;
    let forms = reader.list(form_count, decode_form)?;
    let sticky_layers = sticky::decode(reader, item_count)?;
    Ok(PresentedLayout {
        items,
        sticky_layers,
        content_height,
        background,
        forms,
    })
}
