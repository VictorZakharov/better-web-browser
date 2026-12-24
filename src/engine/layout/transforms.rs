//! Retained affine paint boundaries and exact local hit geometry.
//! ResizeObserver continues to use untransformed layout boxes.
use super::*;
use crate::engine::{affine::Affine2D, motion::TransformMotion};
mod geometry;
pub(crate) use geometry::Geometry;

/// The transform a box is painted with, and how it moves while an effect runs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UsedTransform {
    pub(crate) matrix: Affine2D,
    pub(crate) motion: Option<Box<TransformMotion>>,
}

impl UsedTransform {
    /// The offset when moving the painted items replaces a paint group.
    pub(super) fn fixed_translation(&self) -> Option<(f32, f32)> {
        self.motion
            .is_none()
            .then(|| self.matrix.translation())
            .flatten()
    }

    pub(super) fn is_identity(&self) -> bool {
        self.motion.is_none() && self.matrix == Affine2D::IDENTITY
    }

    /// The same transform for a box whose origin moves to `(x, y)`.
    pub(super) fn moved(mut self, x: f64, y: f64) -> Self {
        self.matrix = Affine2D::translate(x, y)
            .then_local(self.matrix)
            .then_local(Affine2D::translate(-x, -y));
        if let Some(motion) = &mut self.motion {
            motion.translate(x, y);
        }
        self
    }
}

impl ComputedStyle {
    pub(crate) fn transform_from_reference(&self, reference: RectF) -> UsedTransform {
        let (x, y) =
            self.transform_origin
                .resolve(reference.width, reference.height, self.font_size);
        let origin = Affine2D::translate(f64::from(reference.x + x), f64::from(reference.y + y));
        let matrix =
            self.combined_transform()
                .matrix(reference.width, reference.height, self.font_size);
        UsedTransform {
            matrix: origin.then_local(matrix).then_local(Affine2D::translate(
                -f64::from(reference.x + x),
                -f64::from(reference.y + y),
            )),
            motion: self
                .transform_parts(reference.width, reference.height)
                .map(|parts| {
                    Box::new(TransformMotion {
                        origin: [f64::from(reference.x + x), f64::from(reference.y + y)],
                        parts,
                    })
                }),
        }
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn wrap_transform(&mut self, start: usize, transform: UsedTransform) {
        if !self.emit_paint || start >= self.output.items.len() {
            return;
        }
        let Some(bounds) = opacity::range_bounds(&self.output.items[start..]) else {
            return;
        };
        let UsedTransform { matrix, motion } = transform;
        let bounds = matrix.bounds(bounds);
        self.output.items.insert(
            start,
            DisplayItem::BeginTransform {
                bounds,
                matrix,
                motion,
            },
        );
        self.output.items.push(DisplayItem::EndTransform { bounds });
    }

    pub(super) fn transform_geometry(&mut self, node: &NodeRef, matrix: Affine2D) {
        for descendant in self.styles.descendants(node) {
            let id = descendant.id();
            if let Some(rect) = self.output.node_bounds.get_mut(&id) {
                std::sync::Arc::make_mut(&mut self.output.fragments).retain_layout_rect(id, *rect);
                *rect = self.output.transformed.boxes.apply(id, *rect, matrix);
            }
            if let Some(clip) = self.output.clip_paths.get_mut(&id) {
                *clip = self.output.transformed.clips.apply(id, *clip, matrix);
            }
            if let Some(scroll) = self.output.scroll_boxes.get_mut(&id) {
                // Scrolling extents, clamping and client sizes remain layout-space
                // values; only the hit-test clip gets the visual transformation.
                self.output.transformed.ports.apply(id, scroll.port, matrix);
            }
            std::sync::Arc::make_mut(&mut self.output.fragments).transform(id, matrix);
        }
    }
}

#[cfg(test)]
mod tests;
