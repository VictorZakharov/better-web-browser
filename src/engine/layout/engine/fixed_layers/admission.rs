use super::*;

pub(in crate::engine::layout) fn capture(
    tree: &box_tree::BoxTree<'_>,
    node: &NodeRef,
    style: &ComputedStyle,
    retained: &mut FixedLayers,
) -> bool {
    if style.position != Position::Fixed
        || style.display == Display::None
        || node.is_generated_pseudo()
        || matches!(node.tag_name(), Some("html" | "body"))
        || !has_inset_on_each_axis(style)
        || retained.layers.len() >= MAX_LAYERS
        || !tree.can_scope_inline_style_to_target()
    {
        return false;
    }
    let mut ancestors = std::iter::successors(Node::composed_parent(node), Node::composed_parent)
        .filter(|ancestor| ancestor.element().is_some());
    if ancestors.any(|ancestor| holds_descendants(&ancestor, tree.get(&ancestor))) {
        return false;
    }
    let Some(layer) = fixed_layer(tree, node, style) else {
        return false;
    };
    let retained_members: usize = retained.layers.values().map(|v| v.members.len()).sum();
    if layer.members.len() + retained_members > MAX_TOTAL_MEMBERS {
        return false;
    }
    retained.layers.insert(node.id(), layer);
    true
}

/// Whether an ancestor's own box or paint depends on the fixed boxes inside it.
fn holds_descendants(ancestor: &NodeRef, style: &ComputedStyle) -> bool {
    matches!(style.display, Display::None | Display::Inline)
        || matches!(
            style.position,
            Position::Fixed | Position::Relative | Position::Sticky
        )
        || style.establishes_fixed_position_containing_block()
        || style.zoom != 1.0
        || has_retained_ink(ancestor, style)
}

/// A retained outer effect/clip has ink bounds computed from its children. Do not
/// splice through it: those bounds may also need rebuilding. Root overflow clips
/// are stable viewport/normal-flow bounds; fixed descendants do not extend them.
fn has_retained_ink(ancestor: &NodeRef, style: &ComputedStyle) -> bool {
    style.has_opacity_group()
        || !style.clip_path.is_none()
        || !style.mask_image.0.is_empty()
        || (style.overflow_hidden && !matches!(ancestor.tag_name(), Some("html" | "body")))
}

fn fixed_layer(
    tree: &box_tree::BoxTree<'_>,
    node: &NodeRef,
    style: &ComputedStyle,
) -> Option<FixedLayer> {
    let mut members = HashSet::new();
    let mut elements = HashSet::new();
    for member in Node::shadow_including_descendants(node) {
        if !insert(&member, &mut members) {
            return None;
        }
        if member.element().is_some() {
            elements.insert(member.id());
        }
    }
    let dom_members = members.clone();
    // Include generated pseudo identities owned by the box tree, not just DOM IDs.
    let mut pending = vec![node.clone()];
    while let Some(member) = pending.pop() {
        if !insert(&member, &mut members) {
            return None;
        }
        pending.extend(tree.children(&member));
    }
    Some(FixedLayer {
        dom_members,
        elements,
        members,
        z_index: style.z_index,
    })
}

/// Whether an out-of-flow box is placed by its insets alone, without its static position.
pub(in crate::engine::layout::engine) fn has_inset_on_each_axis(style: &ComputedStyle) -> bool {
    (style.left != Length::Auto || style.right != Length::Auto)
        && (style.top != Length::Auto || style.bottom != Length::Auto)
}

fn insert(node: &NodeRef, members: &mut HashSet<NodeId>) -> bool {
    if node.shadow_root().is_some()
        || node.is_fullscreen()
        || node.is_popover_open()
        || matches!(
            node.tag_name(),
            Some("input" | "select" | "textarea" | "button" | "iframe" | "video" | "audio")
        )
    {
        return false;
    }
    members.insert(node.id());
    members.len() <= MAX_MEMBERS
}
