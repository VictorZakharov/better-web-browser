//! Cyclic percentage constraints compress an image's minimum, not its preferred width.
//! https://www.w3.org/TR/css-sizing-3/#cyclic-percentage-contribution
use super::*;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(in crate::engine::layout) fn replaced_intrinsic_widths(
        &self,
        atom: &InlineAtom,
        basis: Option<f32>,
    ) -> Option<(f32, f32)> {
        if basis.is_some() {
            return None;
        }
        let (id, minimum) = match atom {
            InlineAtom::Image { node_id, width, .. } => (*node_id, *width),
            InlineAtom::Placeholder {
                node_id: Some(id),
                width,
                ..
            } => (*id, *width),
            _ => return None,
        };
        let node = self.styles.node(id)?;
        if !is_image_like(&node) {
            return None;
        }
        let mut style = self.styles.get(&node).clone();
        if !cyclic(&style.width) && !cyclic(&style.max_width) {
            return None;
        }
        if cyclic(&style.width) {
            style.width = Length::Auto;
        }
        if cyclic(&style.max_width) {
            style.max_width = Length::Auto;
        }
        let mut atoms = Vec::new();
        self.collect_image(
            &node,
            &style,
            &mut atoms,
            InlineContainingBlock {
                width: 0.0,
                height: None,
            },
        );
        let preferred = atoms.first().and_then(|atom| match atom {
            InlineAtom::Image { width, .. } | InlineAtom::Placeholder { width, .. } => Some(*width),
            _ => None,
        })?;
        Some((minimum, preferred.max(minimum)))
    }
}

fn is_image_like(node: &NodeRef) -> bool {
    match node.tag_name() {
        Some("img" | "image" | "video" | "canvas") => true,
        Some("input") => node
            .attr("type")
            .is_some_and(|kind| kind.eq_ignore_ascii_case("image")),
        _ => false,
    }
}

fn cyclic(length: &Length) -> bool {
    length.has_percentage()
}
