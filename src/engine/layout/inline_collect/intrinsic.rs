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

    /// The content width that a replaced element or form control has without a `width` of its own:
    /// its natural width, or the one that its height and aspect ratio give.
    pub(in crate::engine::layout) fn natural_content_width(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        percentage_basis: Option<f32>,
    ) -> Option<f32> {
        let mut style = style.clone();
        style.width = Length::Auto;
        style.min_width = Length::Auto;
        style.max_width = Length::Auto;
        style.margin = Edges::ZERO;
        let mut atoms = Vec::new();
        let containing_block = InlineContainingBlock {
            width: 0.0,
            height: None,
        };
        match node.tag_name()? {
            "img" | "image" | "video" | "canvas" | "iframe" => {
                self.collect_image(node, &style, &mut atoms, containing_block);
            }
            "input" if is_image_button(node) => {
                self.collect_image(node, &style, &mut atoms, containing_block);
            }
            "input" | "textarea" | "select" => {
                self.collect_input(node, &style, &mut atoms, containing_block);
            }
            "svg" => return Some(self.natural_svg_width(node, &style, percentage_basis)),
            _ => return None,
        }
        let insets = style.padding.resolve(0.0, style.font_size).horizontal()
            + style
                .border_width
                .resolve(0.0, style.font_size)
                .horizontal();
        // `measure_atom` would remember these short-lived atoms by their address.
        let outer = match atoms.first()? {
            InlineAtom::Image { width, .. }
            | InlineAtom::Control { width, .. }
            | InlineAtom::Placeholder { width, .. } => *width,
            _ => return None,
        };
        Some((outer - insets).max(0.0))
    }

    /// An inline SVG fills its containing block, except where its own size decides the box.
    /// There it takes the width that its height and `viewBox` give, or 300 pixels.
    /// https://drafts.csswg.org/css-images-3/#default-object-size
    fn natural_svg_width(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        percentage_basis: Option<f32>,
    ) -> f32 {
        let length = |attribute, css: &Length, basis| {
            resolve_svg_replaced_length(node, attribute, css.clone(), basis, style.font_size)
        };
        if let Some(width) = length("width", &style.width, percentage_basis) {
            return width.max(0.0);
        }
        let ratio = node
            .attr("viewBox")
            .and_then(|_| self.image_dimensions(&inline_svg_key(node)))
            .filter(|(_, height)| *height > 0)
            .map(|(width, height)| width as f32 / height as f32);
        length("height", &style.height, None)
            .zip(ratio)
            .map_or(300.0, |(height, ratio)| (height * ratio).max(0.0))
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
