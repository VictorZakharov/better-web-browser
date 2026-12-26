//! The presentation of a native control, shared by inline and block formatting contexts.
use super::*;

/// The border box a control is painted in, and the edges inside it.
pub(in crate::engine::layout) struct ControlFrame {
    pub(in crate::engine::layout) rect: RectF,
    pub(in crate::engine::layout) borders: ResolvedEdges,
    pub(in crate::engine::layout) padding: ResolvedEdges,
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// `select` is the parsed content of a `select` element.
    pub(in crate::engine::layout) fn control_spec(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        (kind, value): (ControlKind, String),
        select: Option<SelectData>,
        frame: ControlFrame,
    ) -> ControlSpec {
        let ControlFrame {
            rect,
            borders,
            padding,
        } = frame;
        let (icon_url, icon_width, icon_height) = self
            .control_background_icon(style, rect.width, rect.height)
            .map_or((None, 0.0, 0.0), |(url, width, height)| {
                (Some(url), width, height)
            });
        let (invalid, validation_message) = control_feedback(node);
        let label = select.as_ref().map_or_else(
            || input_control_label(node, kind, &value),
            |select| select.label(),
        );
        ControlSpec {
            checkable: checkable_state(node, style, kind),
            authored_content: false,
            node_id: node_id(node),
            rect,
            kind,
            name: node.attr("name").unwrap_or_default(),
            label,
            value,
            selected_index: select.as_ref().map_or(-1, |select| select.selected_index),
            options: select.map_or_else(Vec::new, |select| select.options),
            placeholder: node
                .attr("placeholder")
                .or_else(|| node.attr("title"))
                .unwrap_or_default(),
            form_id: nearest_form(node).map(|form| node_id(&form)),
            background_color: self.control_background_color(node, style, kind),
            text_color: style.color,
            placeholder_color: self
                .styles
                .placeholder_color(node, self.effective_background_color(node)),
            border_colors: style.resolved_border_colors(),
            border_width: [borders.top, borders.right, borders.bottom, borders.left],
            border_radius: resolve_border_radius(
                style.border_radius.clone(),
                rect,
                style.font_size,
            ),
            padding: [padding.top, padding.right, padding.bottom, padding.left],
            font: FontSpec::from_style(style),
            icon_url,
            icon_width,
            icon_height,
            invalid,
            validation_message,
        }
    }
}
