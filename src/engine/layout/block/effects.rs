//! Block effects compose around the completed local paint range, before paint-order sorting.
use super::super::*;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn finish_block_effects(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
        rect: RectF,
        insets: (ResolvedEdges, ResolvedEdges),
        start: usize,
    ) {
        self.wrap_filter(style, start);
        self.wrap_mask(style, rect, start);
        self.wrap_clip_path(node, style, rect, start);
        let reference = if style.transform_box.uses_content() {
            rect.inset(insets.0).inset(insets.1)
        } else {
            rect
        };
        let transform = match self.foreign_transform {
            Some((foreign, matrix)) if foreign == node.id() => {
                super::super::transforms::UsedTransform::fixed(matrix)
            }
            _ => style.transform_from_reference(reference),
        };
        if node.is_generated_pseudo() {
            self.apply_generated_matrix(transform, start);
        } else {
            self.apply_transform_matrix(node.id(), transform, start);
        }
        self.wrap_opacity(start, style.opacity, style.opacity_track());
        if self.emit_paint {
            self.wrap_node_boundary(node, style, start);
        }
    }

    /// Marks the paint of a node that is moved, faded or transformed later without layout.
    fn wrap_node_boundary(&mut self, node: &NodeRef, style: &ComputedStyle, start: usize) {
        let retained_fixed = super::super::engine::fixed_layers::capture(
            self.styles,
            node,
            style,
            &mut self.output.fixed_layers,
        );
        if style.position == Position::Sticky
            || retained_fixed
            || ((style.has_opacity_group() || style.keeps_transform_group())
                && !node.is_generated_pseudo())
        {
            self.output.items.insert(
                start,
                DisplayItem::NodeBoundary {
                    node_id: node.id(),
                    entering: true,
                },
            );
            self.output.items.push(DisplayItem::NodeBoundary {
                node_id: node.id(),
                entering: false,
            });
        }
    }
}
