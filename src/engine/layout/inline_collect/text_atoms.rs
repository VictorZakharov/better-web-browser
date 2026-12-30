//! CSS whitespace processing with a DOM UTF-16 source map.
use super::*;
use fragments::{PendingSpace, SourceUnit};

pub(super) fn collect_text_atoms(
    text: &str,
    style: &ComputedStyle,
    link: Option<(String, NodeId)>,
    source_node: Option<NodeId>,
    color_owner: NodeId,
    output: &mut Vec<InlineAtom>,
    pending: &mut PendingSpace,
) {
    let mut words = Words {
        text: String::new(),
        units: Vec::new(),
        style,
        link,
        source_node,
        color_owner,
        output,
    };
    let preserves_spaces = style.white_space.preserves_spaces();
    let mut offset = 0;
    let mut chars = text.chars().peekable();
    while let Some(mut ch) = chars.next() {
        let start = offset;
        offset += ch.len_utf16() as u32;
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
                offset += 1;
            }
            ch = '\n';
        }
        let unit = SourceUnit {
            node: source_node,
            start,
            end: offset,
        };
        if preserves_spaces {
            words.push_preserved(ch, unit);
        } else {
            words.push_collapsible(ch, unit, pending);
        }
    }
    words.emit();
}

/// The word being read, which becomes one atom of `output` when it ends.
struct Words<'a> {
    text: String,
    units: Vec<SourceUnit>,
    style: &'a ComputedStyle,
    link: Option<(String, NodeId)>,
    source_node: Option<NodeId>,
    color_owner: NodeId,
    output: &'a mut Vec<InlineAtom>,
}

impl Words<'_> {
    fn push(&mut self, ch: char, unit: SourceUnit) {
        self.text.push(ch);
        self.units.extend(std::iter::repeat_n(unit, ch.len_utf16()));
    }

    fn push_preserved(&mut self, ch: char, unit: SourceUnit) {
        if ch == '\n' {
            self.emit();
            self.output.push(InlineAtom::Break);
            return;
        }
        // Preserved spaces belong to the preceding line, unlike collapsed spaces.
        // CSS Text §3/§4: pre-wrap permits a break after each space sequence.
        if self.style.white_space.wraps()
            && !matches!(ch, ' ' | '\t')
            && self.text.ends_with([' ', '\t'])
        {
            self.emit();
        }
        self.push(ch, unit);
    }

    fn push_collapsible(&mut self, ch: char, unit: SourceUnit, pending: &mut PendingSpace) {
        if !matches!(ch, ' ' | '\t' | '\n' | '\u{000c}') {
            if let Some(space) = pending.take() {
                self.text.push(' ');
                self.units.push(space);
            }
            self.push(ch, unit);
            return;
        }
        self.emit();
        if let Some(space) = pending.as_mut() {
            if space.node == unit.node {
                space.end = unit.end;
            }
        } else {
            *pending = Some(unit);
        }
    }

    fn emit(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let mut atom = text_atom(
            std::mem::take(&mut self.text),
            self.style,
            self.link.clone(),
            self.source_node,
            Some(self.color_owner),
        );
        if let InlineAtom::Text { source_units, .. } = &mut atom {
            *source_units = std::mem::take(&mut self.units);
        }
        self.output.push(atom);
    }
}

pub(super) fn pending_space_atom(
    pending: &mut PendingSpace,
    style: &ComputedStyle,
    color_owner: Option<NodeId>,
    link: Option<(String, NodeId)>,
) -> InlineAtom {
    let mut atom = text_atom(" ".into(), style, link, None, color_owner);
    if let InlineAtom::Text { source_units, .. } = &mut atom {
        source_units.extend(pending.take());
    }
    atom
}

pub(super) fn text_atom(
    text: String,
    style: &ComputedStyle,
    link: Option<(String, NodeId)>,
    source_node: Option<NodeId>,
    color_owner: Option<NodeId>,
) -> InlineAtom {
    let (link, interaction_node) = match link {
        Some((url, node_id)) => (Some(url), Some(node_id)),
        None => (None, source_node),
    };
    InlineAtom::Text {
        text,
        font: FontSpec::from_style(style),
        color: style.color,
        link,
        node_id: interaction_node,
        source_node,
        color_owner,
        source_units: Vec::new(),
        text_transform: style.text_transform,
        small_caps: style.font_small_caps,
        visible: style.visibility,
        preserve_space: style.white_space.preserves_spaces(),
        line_height: style.line_height,
        normal_line_height: style.normal_line_height(),
        no_wrap: !style.white_space.wraps(),
        breaks: WordBreaks::of(style),
    }
}
