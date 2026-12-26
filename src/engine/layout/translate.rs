use super::transforms::UsedTransform;
use super::*;

#[cfg(test)]
mod tests;

pub(crate) fn translate_display_items(items: &mut [DisplayItem], offset_x: f32, offset_y: f32) {
    let shift = |rect: &mut RectF| shift(rect, offset_x, offset_y);
    for item in items {
        match item {
            DisplayItem::NodeBoundary { .. } | DisplayItem::PaintBoundary { .. } => {}
            DisplayItem::BeginClip { bounds: rect }
            | DisplayItem::EndClip { bounds: rect }
            | DisplayItem::BeginOpacity { bounds: rect, .. }
            | DisplayItem::BeginMask { bounds: rect, .. }
            | DisplayItem::EndMask { bounds: rect }
            | DisplayItem::EndOpacity { bounds: rect }
            | DisplayItem::EndTransform { bounds: rect }
            | DisplayItem::SolidRect { rect, .. }
            | DisplayItem::BorderRect { rect, .. }
            | DisplayItem::Text { rect, .. }
            | DisplayItem::EmbeddedFrame { rect, .. } => shift(rect),
            DisplayItem::BeginTransform {
                bounds,
                matrix,
                motion,
            } => {
                translate_transform(matrix, motion.as_deref_mut(), offset_x, offset_y);
                shift(bounds);
            }
            DisplayItem::Image { rect, clip, .. } => {
                if let Some(clip) = clip {
                    shift(clip);
                }
                shift(rect);
            }
            DisplayItem::BackgroundImage {
                clip_rect: outer,
                tile_rect: inner,
                ..
            }
            | DisplayItem::CssGradient {
                clip_rect: outer,
                tile_rect: inner,
                ..
            }
            | DisplayItem::CssBoxShadow {
                bounds: outer,
                edge: inner,
                ..
            } => {
                shift(outer);
                shift(inner);
            }
            DisplayItem::Control(spec) => shift(&mut spec.rect),
            DisplayItem::BeginCssMask {
                bounds,
                layers,
                outline,
                ..
            } => {
                translate_display_items(layers, offset_x, offset_y);
                for point in outline.iter_mut().flat_map(|outline| &mut outline.points) {
                    point[0] += offset_x;
                    point[1] += offset_y;
                }
                shift(bounds);
            }
        }
    }
}

#[inline]
fn shift(rect: &mut RectF, offset_x: f32, offset_y: f32) {
    rect.x += offset_x;
    rect.y += offset_y;
}

/// Moving an already transformed range also moves its coordinate origin.
fn translate_transform(
    matrix: &mut crate::engine::affine::Affine2D,
    motion: Option<&mut crate::engine::motion::TransformMotion>,
    offset_x: f32,
    offset_y: f32,
) {
    use crate::engine::affine::Affine2D;
    *matrix = Affine2D::translate(f64::from(offset_x), f64::from(offset_y))
        .then_local(*matrix)
        .then_local(Affine2D::translate(
            -f64::from(offset_x),
            -f64::from(offset_y),
        ));
    if let Some(motion) = motion {
        motion.translate(offset_x.into(), offset_y.into());
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn apply_generated_matrix(&mut self, transform: UsedTransform, item_start: usize) {
        if let Some((x, y)) = transform.fixed_translation() {
            if x != 0.0 || y != 0.0 {
                translate_display_items(&mut self.output.items[item_start..], x, y);
            }
        } else {
            self.wrap_transform(item_start, transform);
        }
    }

    pub(super) fn translate_layout_subtree(
        &mut self,
        node: Option<&NodeRef>,
        item_start: usize,
        item_end: usize,
        offset_x: f32,
        offset_y: f32,
    ) {
        translate_display_items(
            &mut self.output.items[item_start..item_end],
            offset_x,
            offset_y,
        );
        let Some(node) = node else {
            return;
        };
        // Assigned nodes belong to the composed box subtree, not necessarily this DOM subtree.
        // Translate their CSSOM bounds with the paint range while excluding unassigned/fallback
        // content that does not participate in these boxes.
        for descendant in self.styles.descendants(node) {
            self.output
                .transformed
                .boxes
                .translate(descendant.id(), offset_x, offset_y);
            self.output
                .transformed
                .clips
                .translate(descendant.id(), offset_x, offset_y);
            self.output
                .transformed
                .ports
                .translate(descendant.id(), offset_x, offset_y);
            std::sync::Arc::make_mut(&mut self.output.fragments).translate(
                descendant.id(),
                offset_x,
                offset_y,
            );
            if let Some(scroll) = self.output.scroll_boxes.get_mut(&descendant.id()) {
                scroll.port.x += offset_x;
                scroll.port.y += offset_y;
            }
            if let Some(clip) = self.output.clip_paths.get_mut(&descendant.id()) {
                clip.x += offset_x;
                clip.y += offset_y;
            }
            if let Some(rect) = self.output.node_bounds.get_mut(&descendant.id()) {
                rect.x += offset_x;
                rect.y += offset_y;
            }
        }
    }

    pub(super) fn apply_transform_matrix(
        &mut self,
        node_id: NodeId,
        transform: UsedTransform,
        item_start: usize,
    ) {
        let Some(node) = self.styles.node(node_id) else {
            return;
        };
        if transform.is_identity() {
            return;
        }
        if transform.matrix != crate::engine::affine::Affine2D::IDENTITY {
            self.transform_geometry(&node, transform.matrix);
        }
        if let Some((offset_x, offset_y)) = transform.fixed_translation() {
            // Preserve the inexpensive translated display list, but do not move
            // the logical boxes used by offset/client geometry a second time.
            translate_display_items(&mut self.output.items[item_start..], offset_x, offset_y);
        } else {
            self.wrap_transform(item_start, transform);
        }
    }
}
