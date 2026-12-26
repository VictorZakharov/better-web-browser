//! Retained affine paint boundaries and exact local hit geometry.
//! ResizeObserver continues to use untransformed layout boxes.
use super::*;
use crate::engine::{affine::Affine2D, motion::TransformMotion};
mod geometry;
mod retained;
pub(crate) use geometry::Geometry;

/// The transform a box is painted with, and how it moves while an effect runs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UsedTransform {
    pub(crate) matrix: Affine2D,
    pub(crate) motion: Option<Box<TransformMotion>>,
    /// Paints as a group even as a plain translation (`ComputedStyle::keeps_transform_group`).
    keeps_group: bool,
}

impl UsedTransform {
    /// A transform that no CSS property gives and nothing animates.
    pub(super) fn fixed(matrix: Affine2D) -> Self {
        Self {
            matrix,
            motion: None,
            keeps_group: false,
        }
    }

    /// The offset when moving the painted items replaces a paint group.
    pub(super) fn fixed_translation(&self) -> Option<(f32, f32)> {
        (!self.is_group())
            .then(|| self.matrix.translation())
            .flatten()
    }

    fn is_group(&self) -> bool {
        self.keeps_group || self.motion.is_some()
    }

    pub(super) fn is_identity(&self) -> bool {
        !self.is_group() && self.matrix == Affine2D::IDENTITY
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
        self.transform_about(
            [f64::from(reference.x + x), f64::from(reference.y + y)],
            reference.width,
            reference.height,
        )
    }

    /// The transform of a reference box of this size around `origin`.
    fn transform_about(&self, [x, y]: [f64; 2], width: f32, height: f32) -> UsedTransform {
        let matrix = self
            .combined_transform()
            .matrix(width, height, self.font_size);
        UsedTransform {
            matrix: Affine2D::translate(x, y)
                .then_local(matrix)
                .then_local(Affine2D::translate(-x, -y)),
            motion: self.transform_parts(width, height).map(|parts| {
                Box::new(TransformMotion {
                    origin: [x, y],
                    parts,
                })
            }),
            keeps_group: self.keeps_transform_group(),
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
        let UsedTransform { matrix, motion, .. } = transform;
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
        self.output.transform_boxes(self.styles, node, matrix);
    }
}

#[cfg(test)]
mod tests;
