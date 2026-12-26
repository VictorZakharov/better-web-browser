use super::super::*;
use super::frame::BlockFrame;
use crate::engine::layout::controls::ControlFrame;

#[cfg(test)]
mod tests;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn fit_content_width(&mut self, node: &NodeRef, basis: f32, available: f32) -> f32 {
        // HTML's UA widths for buttons and open popovers are fit-content.
        // Their out-of-flow descendants do not contribute to intrinsic size.
        // https://html.spec.whatwg.org/multipage/rendering.html
        let margins = self
            .styles
            .get(node)
            .margin
            .resolve(basis, self.styles.get(node).font_size);
        let (minimum, preferred) = self.float_intrinsic_widths(node, basis);
        (preferred - margins.horizontal()).min(available.max(minimum - margins.horizontal()))
    }

    pub(super) fn project_control(
        &mut self,
        frame: &BlockFrame<'_>,
        control: Option<(ControlKind, String)>,
        rect: RectF,
    ) {
        let BlockFrame {
            node,
            style,
            borders,
            padding,
            authored_button,
            ..
        } = *frame;
        if self.emit_paint
            && style.visibility
            && let Some((kind, value)) = control
        {
            let select = (kind == ControlKind::Select).then(|| select_data(node));
            let box_edges = ControlFrame {
                rect,
                borders,
                padding,
            };
            let mut spec = self.control_spec(node, style, (kind, value), select, box_edges);
            spec.authored_content = authored_button;
            if node.tag_name() == Some("button") {
                spec.value = node.attr("value").unwrap_or_default();
            }
            self.output.items.push(DisplayItem::Control(Box::new(spec)));
        }
    }
}
