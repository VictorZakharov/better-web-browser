//! CSSOM offset geometry remains unscrolled; hit testing uses visual scroll translations.
use super::*;

impl LayoutOutput {
    pub fn visual_rect(&self, node: &NodeRef) -> Option<RectF> {
        let mut rect = *self.node_bounds.get(&node.id())?;
        if let Some((x, y)) = self.sticky_offsets.get(&node.id()) {
            rect.x += x;
            rect.y += y;
        }
        if node.is_popover_open() {
            return Some(rect);
        }
        for parent in std::iter::successors(Node::composed_parent(node), Node::composed_parent) {
            if let Some((x, y)) = self.sticky_offsets.get(&parent.id()) {
                rect.x += x;
                rect.y += y;
            }
            if let Some(scroll) = self.scroll_boxes.get(&parent.id()) {
                // Scroll offsets are layout-space distances. Only the scroll
                // container and its ancestors transform this displacement;
                // a child's own transform must not rotate its parent's scroll.
                let (x, y) =
                    self.transformed
                        .ports
                        .vector(parent.id(), scroll.offset_x, scroll.offset_y);
                rect.x -= x;
                rect.y -= y;
            }
            // The top-layer root has the viewport as its containing block; its DOM
            // ancestors cannot scroll or clip its visual geometry.
            if parent.is_popover_open() {
                break;
            }
        }
        Some(rect)
    }

    pub fn point_in_scroll_clips(&self, node: &NodeRef, x: f32, y: f32) -> bool {
        for parent in std::iter::successors(Some(node.clone()), Node::composed_parent) {
            // An ancestor without geometry clips nothing.
            match self.clip_path_contains(&parent, x, y) {
                Some(true) => {}
                Some(false) => return false,
                None => continue,
            }
            if parent.id() != node.id() {
                match self.scroll_port_contains(&parent, x, y) {
                    Some(true) => {}
                    Some(false) => return false,
                    None => continue,
                }
            }
            if parent.is_popover_open() {
                break;
            }
        }
        true
    }

    /// Whether the point is inside the node's clip path, if it has one. `None` when the node's
    /// place is unknown.
    fn clip_path_contains(&self, node: &NodeRef, x: f32, y: f32) -> Option<bool> {
        let Some(clip) = self.clip_paths.get(&node.id()) else {
            return Some(true);
        };
        let raw = self.node_bounds.get(&node.id())?;
        let visual = self.visual_rect(node)?;
        let (local_x, local_y) = (x - visual.x + raw.x, y - visual.y + raw.y);
        let transformed = self
            .transformed
            .clips
            .contains(node.id(), local_x, local_y, true, true);
        Some(transformed.unwrap_or_else(|| {
            let clip = displaced(*clip, *raw, visual);
            !(x < clip.x || x >= clip.right() || y < clip.y || y >= clip.bottom())
        }))
    }

    /// Whether the point is inside the node's scrollport on the axes it clips, if it has one.
    /// `None` when the node's place is unknown.
    fn scroll_port_contains(&self, node: &NodeRef, x: f32, y: f32) -> Option<bool> {
        let Some(scroll) = self.scroll_boxes.get(&node.id()) else {
            return Some(true);
        };
        let raw = self.node_bounds.get(&node.id())?;
        let visual = self.visual_rect(node)?;
        let transformed = self.transformed.ports.contains(
            node.id(),
            x - visual.x + raw.x,
            y - visual.y + raw.y,
            scroll.clip_x,
            scroll.clip_y,
        );
        Some(transformed.unwrap_or_else(|| {
            let port = displaced(scroll.port, *raw, visual);
            !(scroll.clip_x && (x < port.x || x >= port.right()))
                && !(scroll.clip_y && (y < port.y || y >= port.bottom()))
        }))
    }
}

/// Moves a layout-space rectangle of a box to where scrolling has put that box.
fn displaced(rect: RectF, raw: RectF, visual: RectF) -> RectF {
    RectF {
        x: rect.x + visual.x - raw.x,
        y: rect.y + visual.y - raw.y,
        ..rect
    }
}
