use super::*;
use crate::limits::{
    MAX_ACCESSIBILITY_COORDINATE, MAX_ACCESSIBILITY_EDGES, MAX_ACCESSIBILITY_NODE_TEXT_BYTES,
    MAX_ACCESSIBILITY_NODES, MAX_ACCESSIBILITY_TOTAL_TEXT_BYTES,
};
use crate::renderer_protocol::wire::{WireReader, WireWriter, charge};
use std::collections::HashSet;
#[cfg(test)]
mod checkable_tests;

pub(super) fn encode(
    writer: &mut WireWriter,
    update: &AccessibilityUpdate,
) -> Result<(), ProtocolError> {
    validate_update(update)?;
    writer.bool(update.full);
    writer.u128(update.root.get());
    writer.u128(update.focus.get());
    writer.u32(update.nodes.len() as u32);
    for node in &update.nodes {
        encode_node(writer, node)?;
    }
    encode_ids(writer, &update.added);
    encode_ids(writer, &update.removed);
    Ok(())
}

fn encode_node(writer: &mut WireWriter, node: &SemanticNode) -> Result<(), ProtocolError> {
    writer.u128(node.id.get());
    writer.u8(role_tag(node.role));
    writer.string(&node.name)?;
    writer.string(&node.value)?;
    writer.string(&node.description)?;
    encode_rect(writer, node.bounds);
    encode_ids(writer, &node.children);
    writer.optional(node.level, WireWriter::u32);
    writer.bool(node.disabled);
    writer.bool(node.read_only);
    writer.u8(action_bits(node.actions));
    writer.optional(node.selection, |writer, selection| {
        writer.u32(selection.start);
        writer.u32(selection.end);
    });
    // Only the appended checkable roles carry this byte; older role encodings stay stable.
    if is_checkable(node.role) {
        writer.u8(match node.checked.unwrap() {
            SemanticChecked::False => 0,
            SemanticChecked::True => 1,
            SemanticChecked::Mixed => 2,
        });
    }
    Ok(())
}

fn encode_ids(writer: &mut WireWriter, ids: &[DocumentNodeId]) {
    writer.u32(ids.len() as u32);
    for id in ids {
        writer.u128(id.get());
    }
}

fn is_checkable(role: SemanticRole) -> bool {
    matches!(role, SemanticRole::Checkbox | SemanticRole::Radio)
}

pub(super) fn decode(reader: &mut WireReader<'_>) -> Result<AccessibilityUpdate, ProtocolError> {
    let full = reader.bool()?;
    let root = decode_id(reader)?;
    let focus = decode_id(reader)?;
    let count = reader.count(MAX_ACCESSIBILITY_NODES, "accessibility nodes")?;
    let update = AccessibilityUpdate {
        full,
        root,
        focus,
        nodes: reader.list(count, decode_node)?,
        added: decode_ids(reader, "added accessibility nodes")?,
        removed: decode_ids(reader, "removed accessibility nodes")?,
    };
    validate_update(&update)?;
    Ok(update)
}

fn decode_node(reader: &mut WireReader<'_>) -> Result<SemanticNode, ProtocolError> {
    let id = decode_id(reader)?;
    let role = reader.u8().and_then(decode_role)?;
    let [name, value, description] =
        reader.array(|reader| reader.string(MAX_ACCESSIBILITY_NODE_TEXT_BYTES))?;
    let bounds = decode_rect(reader)?;
    let children = decode_ids(reader, "accessibility children")?;
    let level = reader.optional(WireReader::u32)?;
    let [disabled, read_only] = reader.array(WireReader::bool)?;
    Ok(SemanticNode {
        id,
        role,
        name,
        value,
        description,
        bounds,
        children,
        level,
        disabled,
        read_only,
        actions: reader.u8().and_then(decode_action_bits)?,
        selection: reader.optional(decode_selection)?,
        checked: decode_checked(reader, role)?,
    })
}

fn decode_id(reader: &mut WireReader<'_>) -> Result<DocumentNodeId, ProtocolError> {
    reader.u128().and_then(DocumentNodeId::new)
}

fn decode_ids(
    reader: &mut WireReader<'_>,
    field: &'static str,
) -> Result<Vec<DocumentNodeId>, ProtocolError> {
    let count = reader.count(MAX_ACCESSIBILITY_NODES, field)?;
    reader.list(count, decode_id)
}

fn decode_selection(reader: &mut WireReader<'_>) -> Result<SemanticSelection, ProtocolError> {
    Ok(SemanticSelection {
        start: reader.u32()?,
        end: reader.u32()?,
    })
}

fn decode_checked(
    reader: &mut WireReader<'_>,
    role: SemanticRole,
) -> Result<Option<SemanticChecked>, ProtocolError> {
    if !is_checkable(role) {
        return Ok(None);
    }
    match reader.u8()? {
        0 => Ok(Some(SemanticChecked::False)),
        1 => Ok(Some(SemanticChecked::True)),
        2 if role == SemanticRole::Checkbox => Ok(Some(SemanticChecked::Mixed)),
        _ => Err(ProtocolError::InvalidPayload("accessibility checked state")),
    }
}

fn validate_update(update: &AccessibilityUpdate) -> Result<(), ProtocolError> {
    if [&update.added, &update.removed]
        .into_iter()
        .any(|ids| ids.len() > MAX_ACCESSIBILITY_NODES || (update.full && !ids.is_empty()))
        || update.nodes.len() > MAX_ACCESSIBILITY_NODES
    {
        return Err(ProtocolError::InvalidPayload("accessibility update"));
    }
    let mut node_ids = HashSet::with_capacity(update.nodes.len());
    let mut totals = Totals::default();
    for node in &update.nodes {
        validate_node(node, node_ids.insert(node.id))?;
        validate_children(node)?;
        totals.add(node)?;
    }
    if totals.edges > MAX_ACCESSIBILITY_EDGES
        || totals.text_bytes > MAX_ACCESSIBILITY_TOTAL_TEXT_BYTES
    {
        return Err(ProtocolError::InvalidPayload("accessibility budget"));
    }
    validate_changes(update, &node_ids)
}

/// Child references and text bytes seen so far in one update.
#[derive(Default)]
struct Totals {
    edges: usize,
    text_bytes: usize,
}

impl Totals {
    fn add(&mut self, node: &SemanticNode) -> Result<(), ProtocolError> {
        charge(
            &mut self.edges,
            node.children.len(),
            usize::MAX,
            "accessibility edge budget",
        )?;
        for text in [&node.name, &node.value, &node.description] {
            if text.len() > MAX_ACCESSIBILITY_NODE_TEXT_BYTES {
                return Err(ProtocolError::InvalidPayload("accessibility node text"));
            }
            charge(
                &mut self.text_bytes,
                text.len(),
                usize::MAX,
                "accessibility text budget",
            )?;
        }
        Ok(())
    }
}

fn validate_node(node: &SemanticNode, unique: bool) -> Result<(), ProtocolError> {
    if is_checkable(node.role) != node.checked.is_some()
        || (node.role == SemanticRole::Radio && node.checked == Some(SemanticChecked::Mixed))
    {
        return Err(ProtocolError::InvalidPayload("accessibility checked state"));
    }
    if !unique
        || node.level == Some(0)
        || node
            .selection
            .is_some_and(|selection| selection.start > selection.end)
    {
        return Err(ProtocolError::InvalidPayload("accessibility node"));
    }
    validate_rect(node.bounds)
}

fn validate_children(node: &SemanticNode) -> Result<(), ProtocolError> {
    let mut child_ids = HashSet::with_capacity(node.children.len());
    if node
        .children
        .iter()
        .any(|child| *child == node.id || !child_ids.insert(*child))
    {
        return Err(ProtocolError::InvalidPayload("accessibility children"));
    }
    Ok(())
}

fn validate_changes(
    update: &AccessibilityUpdate,
    node_ids: &HashSet<DocumentNodeId>,
) -> Result<(), ProtocolError> {
    let mut added = HashSet::with_capacity(update.added.len());
    if update
        .added
        .iter()
        .any(|id| !added.insert(*id) || !node_ids.contains(id))
    {
        return Err(ProtocolError::InvalidPayload("added accessibility node"));
    }
    let mut removed = HashSet::with_capacity(update.removed.len());
    if update
        .removed
        .iter()
        .any(|id| !removed.insert(*id) || node_ids.contains(id) || *id == update.root)
    {
        return Err(ProtocolError::InvalidPayload("removed accessibility node"));
    }
    if update.full
        && (!node_ids.contains(&update.root)
            || !node_ids.contains(&update.focus)
            || update.nodes.len() != node_ids.len())
    {
        return Err(ProtocolError::InvalidPayload("full accessibility tree"));
    }
    Ok(())
}

fn encode_rect(writer: &mut WireWriter, rect: RectF) {
    writer.f32(rect.x);
    writer.f32(rect.y);
    writer.f32(rect.width);
    writer.f32(rect.height);
}

fn decode_rect(reader: &mut WireReader<'_>) -> Result<RectF, ProtocolError> {
    let rect = RectF {
        x: reader.f32()?,
        y: reader.f32()?,
        width: reader.f32()?,
        height: reader.f32()?,
    };
    validate_rect(rect)?;
    Ok(rect)
}

fn validate_rect(rect: RectF) -> Result<(), ProtocolError> {
    if rect.x.is_finite()
        && rect.y.is_finite()
        && rect.width.is_finite()
        && rect.height.is_finite()
        && (-MAX_ACCESSIBILITY_COORDINATE..=MAX_ACCESSIBILITY_COORDINATE).contains(&rect.x)
        && (-MAX_ACCESSIBILITY_COORDINATE..=MAX_ACCESSIBILITY_COORDINATE).contains(&rect.y)
        && (0.0..=MAX_ACCESSIBILITY_COORDINATE).contains(&rect.width)
        && (0.0..=MAX_ACCESSIBILITY_COORDINATE).contains(&rect.height)
    {
        Ok(())
    } else {
        Err(ProtocolError::InvalidPayload("accessibility bounds"))
    }
}

fn action_bits(actions: SemanticActions) -> u8 {
    u8::from(actions.focus) | (u8::from(actions.invoke) << 1) | (u8::from(actions.set_value) << 2)
}

fn decode_action_bits(bits: u8) -> Result<SemanticActions, ProtocolError> {
    if bits & !0b111 != 0 {
        return Err(ProtocolError::InvalidPayload("accessibility actions"));
    }
    Ok(SemanticActions {
        focus: bits & 1 != 0,
        invoke: bits & 2 != 0,
        set_value: bits & 4 != 0,
    })
}

fn role_tag(role: SemanticRole) -> u8 {
    role as u8 + 1
}

fn decode_role(tag: u8) -> Result<SemanticRole, ProtocolError> {
    const ROLES: &[SemanticRole] = &[
        SemanticRole::RootWebArea,
        SemanticRole::TextRun,
        SemanticRole::Paragraph,
        SemanticRole::Heading,
        SemanticRole::Link,
        SemanticRole::Button,
        SemanticRole::TextInput,
        SemanticRole::MultilineTextInput,
        SemanticRole::PasswordInput,
        SemanticRole::SearchInput,
        SemanticRole::ComboBox,
        SemanticRole::List,
        SemanticRole::ListItem,
        SemanticRole::Table,
        SemanticRole::RowGroup,
        SemanticRole::Row,
        SemanticRole::Cell,
        SemanticRole::RowHeader,
        SemanticRole::ColumnHeader,
        SemanticRole::Image,
        SemanticRole::Form,
        SemanticRole::Main,
        SemanticRole::Navigation,
        SemanticRole::Header,
        SemanticRole::Footer,
        SemanticRole::Article,
        SemanticRole::Section,
        SemanticRole::Checkbox,
        SemanticRole::Radio,
    ];
    tag.checked_sub(1)
        .and_then(|index| ROLES.get(index as usize))
        .copied()
        .ok_or(ProtocolError::InvalidPayload("accessibility role"))
}
