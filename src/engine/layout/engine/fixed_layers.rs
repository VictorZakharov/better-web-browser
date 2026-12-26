//! Reflow independent viewport-fixed boxes without rebuilding unrelated normal flow.
//! CSS Position 3 §2.1/§3.5: fixed boxes are out of flow, but auto insets depend on
//! static position and transformed/contained ancestors can change their containing block.
//! https://www.w3.org/TR/css-position-3/#fixed-pos
use super::*;
mod admission;
mod image_inputs;
mod splice;
pub(in crate::engine::layout) use admission::capture;
pub(super) use admission::has_inset_on_each_axis;
pub(super) use image_inputs::retain as retain_image_inputs;

#[cfg(test)]
mod tests;

const MAX_LAYERS: usize = 16;
const MAX_MEMBERS: usize = 4096;
const MAX_TOTAL_MEMBERS: usize = 16384;

pub(super) struct OutputRequest {
    pub emit_paint: bool,
    pub root: Option<NodeRef>,
    pub first_line: u64,
}
impl OutputRequest {
    pub fn paint() -> Self {
        Self {
            emit_paint: true,
            root: None,
            first_line: 0,
        }
    }
    pub fn geometry() -> Self {
        Self {
            emit_paint: false,
            ..Self::paint()
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FixedLayers {
    viewport: [f32; 3],
    layers: HashMap<NodeId, FixedLayer>,
    image_inputs: image_inputs::ImageInputs,
}
impl FixedLayers {
    pub(super) fn new(width: f32, height: f32, style_width: f32) -> Self {
        Self {
            viewport: [width, height, style_width],
            layers: HashMap::new(),
            image_inputs: Default::default(),
        }
    }
}

#[derive(Clone, Debug)]
struct FixedLayer {
    dom_members: HashSet<NodeId>,
    elements: HashSet<NodeId>,
    members: HashSet<NodeId>,
    z_index: Option<i32>,
}

impl LayoutOutput {
    /// Returns false without changing the retained output unless every dirty root has
    /// an independent, anchored fixed owner. Unknown/mixed work takes ordinary layout.
    pub(crate) fn try_refresh_fixed_layers<M: TextMeasurer>(
        &mut self,
        page: &Page,
        viewport: [f32; 3],
        invalidation: &crate::engine::invalidation::RenderInvalidation,
        measurer: &mut M,
    ) -> bool {
        let local_content =
            invalidation.impact.is_local_content_only() && !invalidation.impact.is_style_only();
        if self.fixed_layers.viewport != viewport
            || self.fixed_layers.layers.is_empty()
            || !self.sticky_layers.is_empty()
            || !stays_in_layers(invalidation, local_content)
            || !self.fixed_layers.image_inputs.matches(page)
            || !page_admits_layers(page, viewport, invalidation, local_content)
        {
            return false;
        }
        let Some(owners) = self.fixed_layers.owners(invalidation) else {
            return false;
        };
        let mut replacements = Vec::new();
        let mut total_members: usize = self
            .fixed_layers
            .layers
            .values()
            .map(|layer| layer.members.len())
            .sum();
        let mut first_line = self.fragments.next_line;
        for owner in owners {
            let Some(replacement) =
                self.lay_out_layer(page, owner, measurer, first_line, local_content)
            else {
                return false;
            };
            total_members = total_members
                .saturating_sub(self.fixed_layers.layers[&owner].members.len())
                .saturating_add(replacement.output.fixed_layers.layers[&owner].members.len());
            if total_members > MAX_TOTAL_MEMBERS {
                return false;
            }
            first_line = replacement.output.fragments.next_line;
            replacements.push(replacement);
        }
        // Every check/partial layout completes before mutation. Replacing back-to-front
        // keeps both paint and hit-order offsets stable across independent siblings.
        replacements.sort_by_key(|layer| std::cmp::Reverse(layer.items.start));
        for layer in replacements {
            splice::replace(self, layer.items, layer.nodes, layer.owner, layer.output);
        }
        image_inputs::retain(page, self);
        true
    }

    /// Lays out one fixed layer again, or returns `None` when its result cannot replace the
    /// retained one alone.
    fn lay_out_layer<M: TextMeasurer>(
        &self,
        page: &Page,
        owner: NodeId,
        measurer: &mut M,
        first_line: u64,
        local_content: bool,
    ) -> Option<LayerReplacement> {
        let viewport = self.fixed_layers.viewport;
        let root = page.dom.find_node(owner)?;
        let old = &self.fixed_layers.layers[&owner];
        let styles = page.cached_style_for_viewport(viewport[2], viewport[1])?;
        if styles.get(&root).z_index != old.z_index {
            return None;
        }
        let items = splice::item_range(&self.items, owner)?;
        let nodes = splice::node_range(&self.node_paint_order, &old.members)?;
        let output = layout_page_for_output(
            page,
            viewport[0],
            viewport[1],
            viewport[2],
            measurer,
            OutputRequest {
                emit_paint: true,
                root: Some(root),
                first_line,
            },
        );
        let new = output.fixed_layers.layers.get(&owner)?;
        old.is_replaced_by(new, &output, local_content)
            .then_some(LayerReplacement {
                items,
                nodes,
                owner,
                output,
            })
    }
}

/// A layer laid out again, and the paint and hit-order ranges it takes over.
struct LayerReplacement {
    items: std::ops::Range<usize>,
    nodes: std::ops::Range<usize>,
    owner: NodeId,
    output: LayoutOutput,
}

impl FixedLayer {
    fn is_replaced_by(&self, new: &Self, output: &LayoutOutput, local_content: bool) -> bool {
        let members = if local_content {
            &new.members
        } else {
            &self.members
        };
        (local_content || new.dom_members == self.dom_members)
            && new.elements == self.elements
            && output.sticky_layers.is_empty()
            && !output.items.iter().any(|item| {
                matches!(
                    item,
                    DisplayItem::Control(_) | DisplayItem::EmbeddedFrame { .. }
                )
            })
            && output.node_bounds.keys().all(|id| members.contains(id))
    }
}

impl FixedLayers {
    /// The layers that hold every node of `invalidation`, or `None` when some node is in none.
    fn owners(
        &self,
        invalidation: &crate::engine::invalidation::RenderInvalidation,
    ) -> Option<HashSet<NodeId>> {
        let mut owners = HashSet::new();
        for id in invalidation.affected_roots() {
            let (&owner, _) = self
                .layers
                .iter()
                .find(|(_, layer)| layer.members.contains(&id))?;
            owners.insert(owner);
        }
        let held = |id| {
            owners
                .iter()
                .any(|owner| self.layers[owner].members.contains(id))
        };
        invalidation
            .removed_nodes
            .iter()
            .all(held)
            .then_some(owners)
    }
}

/// Whether the changes are of a kind whose effect ends at the changed boxes.
fn stays_in_layers(
    invalidation: &crate::engine::invalidation::RenderInvalidation,
    local_content: bool,
) -> bool {
    let styled =
        invalidation.impact.is_style_only() && !invalidation.impact.affects_intrinsic_size();
    (styled || local_content)
        && !invalidation.rebuild_style_rules
        && (invalidation.removed_nodes.is_empty()
            || local_content && invalidation.removals_are_local)
        && invalidation.affected_roots().next().is_some()
}

fn page_admits_layers(
    page: &Page,
    viewport: [f32; 3],
    invalidation: &crate::engine::invalidation::RenderInvalidation,
    local_content: bool,
) -> bool {
    let Some(styles) = page.cached_style_for_viewport(viewport[2], viewport[1]) else {
        return false;
    };
    let document = &page.dom.document;
    let has_top_layer = || {
        (Node::any_fullscreen_elements() || Node::has_opened_popover(document))
            && Node::shadow_including_descendants(document)
                .any(|node| node.is_fullscreen() || node.is_popover_open())
    };
    styles.can_scope_inline_style_to_target()
        && (!local_content || styles.can_scope_fixed_content(invalidation.impact))
        && !Node::has_embedded_players(document)
        && !has_top_layer()
}
