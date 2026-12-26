//! HTML content that inline SVG places with `foreignObject`.
//
// The SVG backend draws only SVG, so its image leaves these elements out. Each one is laid out
// here as a block in the SVG's user space and transformed onto the page with its contents. It
// paints above the rest of the drawing, whatever its place among its siblings.
// https://svgwg.org/svg2-draft/embedded.html#ForeignObjectElement
use super::*;
use crate::engine::affine::Affine2D;
use svgtypes::{Align, AspectRatio, Length as SvgLength, LengthUnit, ViewBox};

const SVG: &str = "http://www.w3.org/2000/svg";

/// A coordinate system: how it maps to the page, and the viewport percentages refer to.
#[derive(Clone, Copy)]
struct UserSpace {
    matrix: Affine2D,
    width: f64,
    height: f64,
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// Lays out the foreign objects of `svg`, whose viewport is `content` on the page.
    pub(in crate::engine::layout) fn layout_foreign_objects(
        &mut self,
        svg: &NodeRef,
        content: RectF,
    ) {
        if svg.tag_name() != Some("svg") || content.width <= 0.0 || content.height <= 0.0 {
            return;
        }
        let space = viewport_space(
            svg,
            Affine2D::translate(content.x.into(), content.y.into()),
            content.width.into(),
            content.height.into(),
        );
        let Some(space) = space else {
            return;
        };
        let mut pending = Vec::new();
        push_children(&mut pending, svg, space);
        while let Some((node, space)) = pending.pop() {
            let Some(tag) = node
                .tag_name()
                .filter(|_| node.namespace_uri() == Some(SVG))
            else {
                continue;
            };
            let style = self.styles.get(&node);
            if style.display == Display::None {
                continue;
            }
            let mut space = space;
            if let Some(own) = own_transform(&node, style, space) {
                space.matrix = space.matrix.then_local(own);
            }
            match tag {
                "foreignObject" => self.layout_foreign_object(&node, space),
                "svg" => {
                    if let Some(space) = nested_viewport(&node, space) {
                        push_children(&mut pending, &node, space);
                    }
                }
                "g" | "a" | "switch" => push_children(&mut pending, &node, space),
                _ => {}
            }
        }
    }

    fn layout_foreign_object(&mut self, node: &NodeRef, space: UserSpace) {
        let x = length(node, "x", space.width, 0.0);
        let y = length(node, "y", space.height, 0.0);
        if !space.matrix.is_finite() || !x.is_finite() || !y.is_finite() {
            return;
        }
        let outer = self.foreign_transform.replace((node.id(), space.matrix));
        // Not through the retained block results: they do not depend on the drawing's scale.
        self.layout_block_attempt(
            node,
            x as f32,
            y as f32,
            space.width as f32,
            Some(space.height as f32),
            None,
            None,
        );
        self.foreign_transform = outer;
    }
}

/// Queues the drawn children of `node` so that the first one is taken first.
fn push_children(pending: &mut Vec<(NodeRef, UserSpace)>, node: &NodeRef, space: UserSpace) {
    pending.extend(
        rendered_children(node)
            .into_iter()
            .rev()
            .map(|child| (child, space)),
    );
}

/// An element's `transform` attribute, or its CSS transform without one.
fn own_transform(node: &NodeRef, style: &ComputedStyle, space: UserSpace) -> Option<Affine2D> {
    match node.attr("transform") {
        Some(value) => value
            .parse::<svgtypes::Transform>()
            .ok()
            .map(|own| Affine2D([own.a, own.b, own.c, own.d, own.e, own.f])),
        None if style.has_transform() => Some(style.combined_transform().matrix(
            space.width as f32,
            space.height as f32,
            style.font_size,
        )),
        None => None,
    }
}

fn nested_viewport(node: &NodeRef, space: UserSpace) -> Option<UserSpace> {
    let x = length(node, "x", space.width, 0.0);
    let y = length(node, "y", space.height, 0.0);
    let width = length(node, "width", space.width, space.width);
    let height = length(node, "height", space.height, space.height);
    let origin = space.matrix.then_local(Affine2D::translate(x, y));
    viewport_space(node, origin, width, height)
}

/// The children of a container that can be drawn: of a `switch`, only the first element.
/// https://svgwg.org/svg2-draft/struct.html#SwitchElement
fn rendered_children(node: &NodeRef) -> Vec<NodeRef> {
    let children = node.children.borrow();
    let elements = children.iter().filter(|child| child.element().is_some());
    if node.tag_name() == Some("switch") {
        elements.take(1).cloned().collect()
    } else {
        elements.cloned().collect()
    }
}

/// The user space that an `svg` element of this size establishes for its contents.
/// https://svgwg.org/svg2-draft/coords.html#ComputingAViewportsTransform
fn viewport_space(svg: &NodeRef, origin: Affine2D, width: f64, height: f64) -> Option<UserSpace> {
    let Some(view) = svg
        .attr("viewBox")
        .and_then(|value| value.parse::<ViewBox>().ok())
    else {
        return Some(UserSpace {
            matrix: origin,
            width,
            height,
        });
    };
    if !(view.w > 0.0 && view.h > 0.0 && width > 0.0 && height > 0.0) {
        return None;
    }
    let ratio = svg
        .attr("preserveAspectRatio")
        .and_then(|value| value.parse::<AspectRatio>().ok())
        .unwrap_or_default();
    let (mut scale_x, mut scale_y) = (width / view.w, height / view.h);
    if ratio.align != Align::None {
        let scale = if ratio.slice {
            scale_x.max(scale_y)
        } else {
            scale_x.min(scale_y)
        };
        (scale_x, scale_y) = (scale, scale);
    }
    let (along_x, along_y) = alignment_fractions(ratio.align);
    let x = (width - view.w * scale_x) * along_x - view.x * scale_x;
    let y = (height - view.h * scale_y) * along_y - view.y * scale_y;
    Some(UserSpace {
        matrix: origin.then_local(Affine2D([scale_x, 0.0, 0.0, scale_y, x, y])),
        width: view.w,
        height: view.h,
    })
}

/// How much of the free space on each axis lies before the drawing.
fn alignment_fractions(align: Align) -> (f64, f64) {
    match align {
        Align::None | Align::XMinYMin => (0.0, 0.0),
        Align::XMidYMin => (0.5, 0.0),
        Align::XMaxYMin => (1.0, 0.0),
        Align::XMinYMid => (0.0, 0.5),
        Align::XMidYMid => (0.5, 0.5),
        Align::XMaxYMid => (1.0, 0.5),
        Align::XMinYMax => (0.0, 1.0),
        Align::XMidYMax => (0.5, 1.0),
        Align::XMaxYMax => (1.0, 1.0),
    }
}

fn length(node: &NodeRef, name: &str, viewport: f64, initial: f64) -> f64 {
    let Some(length) = node
        .attr(name)
        .and_then(|value| value.trim().parse::<SvgLength>().ok())
    else {
        return initial;
    };
    match length.unit {
        LengthUnit::Percent => length.number * viewport / 100.0,
        LengthUnit::In => length.number * 96.0,
        LengthUnit::Cm => length.number * 96.0 / 2.54,
        LengthUnit::Mm => length.number * 96.0 / 25.4,
        LengthUnit::Pt => length.number * 4.0 / 3.0,
        LengthUnit::Pc => length.number * 16.0,
        // Font-relative positions are rare here; the initial font size stands in.
        LengthUnit::Em => length.number * 16.0,
        LengthUnit::Ex => length.number * 8.0,
        LengthUnit::None | LengthUnit::Px => length.number,
    }
}

#[cfg(test)]
mod tests;
