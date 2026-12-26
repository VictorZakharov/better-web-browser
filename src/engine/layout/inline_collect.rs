use text_atoms::{collect_text_atoms, pending_space_atom};
mod text_atoms;
use super::*;
mod intrinsic;
mod positioned;
mod replaced;
mod replaced_constraints;
use positioned::relative_replaced_offset;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn collect_inline_root(
        &self,
        node: &NodeRef,
        output: &mut Vec<InlineAtom>,
        pending_space: &mut fragments::PendingSpace,
        honor_block_boundaries: bool,
        containing_block: InlineContainingBlock,
    ) {
        // CSS anonymous-block splitting can promote descendants out of a boxless inline anchor.
        // Recover its activation target once at the promoted formatting-root boundary; recursive
        // collection then propagates the link without repeating an ancestor walk for every run.
        let inherited_link = self.recorded_inherited_link(node);
        self.collect_inline(
            node,
            inherited_link,
            &mut InlineRun {
                output,
                pending_space,
                honor_block_boundaries,
                containing_block,
            },
        );
    }

    fn collect_inline(
        &self,
        node: &NodeRef,
        inherited_link: Option<(String, NodeId)>,
        run: &mut InlineRun<'_>,
    ) {
        let style = self.styles.get(node);
        // Positioned descendants have their own layout pass; they never contribute inline
        // atoms or intrinsic widths to normal flow (CSS 2.2, absolute positioning model).
        if style.display == Display::None
            || matches!(style.position, Position::Absolute | Position::Fixed)
        {
            return;
        }
        match &node.data {
            NodeData::Text(text) | NodeData::Cdata(text) => {
                collect_text_atoms(
                    &text.borrow(),
                    style,
                    inherited_link,
                    (!node.is_generated_pseudo_content()).then_some(node.id()),
                    node.id(),
                    run.output,
                    run.pending_space,
                );
            }
            NodeData::Element(_) => self.collect_element(node, style, inherited_link, run),
            _ => {}
        }
    }

    fn collect_element(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        inherited_link: Option<(String, NodeId)>,
        run: &mut InlineRun<'_>,
    ) {
        self.settle_pending_space(node, style, &inherited_link, run);
        let tag = node.tag_name().unwrap_or_default();
        let link = if tag == "a" {
            node.attr("href")
                .and_then(|href| resolve_url(&self.page.source_url, &href))
                .map(|url| (url, node.id()))
                .or(inherited_link)
        } else {
            inherited_link
        };
        let containing_block = run.containing_block;
        match tag {
            "br" => {
                run.output.push(InlineAtom::Break);
                *run.pending_space = None;
            }
            _ if self.is_image_element(node, tag) => {
                self.collect_image(node, style, run.output, containing_block)
            }
            "input" | "textarea" | "select" => {
                self.collect_input(node, style, run.output, containing_block)
            }
            "button" => self.collect_button(node, style, run.output, containing_block),
            "svg" => self.collect_svg(node, style, run.output, containing_block),
            _ => self.collect_container(node, style, link, run),
        }
    }

    /// A pending collapsed space keeps its surrounding style when entering
    /// nowrap or preserved text; do not lose it or carry it past the span.
    fn settle_pending_space(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        inherited_link: &Option<(String, NodeId)>,
        run: &mut InlineRun<'_>,
    ) {
        if run.pending_space.is_some()
            && (style.white_space == WhiteSpace::NoWrap || style.white_space.preserves_spaces())
            && let Some(parent) = Node::composed_parent(node)
            && !self.styles.get(&parent).white_space.preserves_spaces()
        {
            run.push_pending_space(self.styles.get(&parent), parent.id(), inherited_link);
        }
    }

    /// Whether the element is replaced by an image, a video, a canvas or a nested document.
    fn is_image_element(&self, node: &NodeRef, tag: &str) -> bool {
        match tag {
            "img" | "image" | "video" | "iframe" => true,
            "object" => node.represents_content_navigable(),
            "canvas" => self.page.canvas_is_replaced(),
            "input" => is_image_button(node),
            _ => false,
        }
    }

    /// Collects an element that is laid out from its children.
    fn collect_container(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        link: Option<(String, NodeId)>,
        run: &mut InlineRun<'_>,
    ) {
        if matches!(
            style.display,
            Display::InlineBlock | Display::InlineFlex | Display::InlineTable
        ) {
            if run.pending_space.is_some() {
                let parent = Node::composed_parent(node);
                let surrounding = parent.as_ref().map(|n| self.styles.get(n)).unwrap_or(style);
                let owner = parent.as_ref().map_or(node.id(), |parent| parent.id());
                run.push_pending_space(surrounding, owner, &link);
            }
            // Atomic inline boxes have an independent formatting context,
            // including shrink-to-fit sizing, wrapping and block children.
            run.output.push(InlineAtom::BlockBox {
                node: node.clone(),
                height_basis: run.containing_block.height,
            });
        } else if self.needs_inline_box(node, style) {
            run.push_pending_space(style, node.id(), &link);
            let mut children = Vec::new();
            self.collect_inline_children(
                node,
                &link,
                &mut InlineRun {
                    output: &mut children,
                    pending_space: &mut None,
                    ..*run
                },
            );
            run.output.push(InlineAtom::InlineBox {
                children,
                style: Box::new(style.clone()),
                node_id: (!node.is_generated_pseudo()).then_some(node.id()),
            });
        } else if run.honor_block_boundaries && is_block_level(style.display) {
            run.start_line();
            self.collect_inline_children(node, &link, run);
            run.start_line();
        } else {
            self.collect_inline_children(node, &link, run);
        }
    }

    /// CSS 2.2 §10.3.1: auto inline margins are zero, not a reason
    /// to wrap ordinary inline content in an atomic layout box.
    fn needs_inline_box(&self, node: &NodeRef, style: &ComputedStyle) -> bool {
        (style.display == Display::Inline && self.box_children(node).is_empty())
            || !matches!(style.margin.left, Length::Auto | Length::Px(0.0))
            || !matches!(style.margin.right, Length::Auto | Length::Px(0.0))
            || style.padding != Edges::ZERO
            || style.border_width != Edges::ZERO
            || style.background_color.alpha > 0
            || style.background_image.is_some()
            || !style.box_shadows.is_empty()
            || !style.mask_image.0.is_empty()
    }

    fn collect_inline_children(
        &self,
        node: &NodeRef,
        link: &Option<(String, NodeId)>,
        run: &mut InlineRun<'_>,
    ) {
        for child in self.box_children(node).iter() {
            self.collect_inline(child, link.clone(), run);
        }
    }
}

/// Where inline content is collected, and how.
struct InlineRun<'a> {
    output: &'a mut Vec<InlineAtom>,
    pending_space: &'a mut fragments::PendingSpace,
    honor_block_boundaries: bool,
    containing_block: InlineContainingBlock,
}

impl InlineRun<'_> {
    fn push_pending_space(
        &mut self,
        style: &ComputedStyle,
        color_owner: NodeId,
        link: &Option<(String, NodeId)>,
    ) {
        if self.pending_space.is_some() {
            let space =
                pending_space_atom(self.pending_space, style, Some(color_owner), link.clone());
            self.output.push(space);
        }
    }

    /// Ends the line of the content collected so far, if it has one.
    fn start_line(&mut self) {
        if !self.output.is_empty() && !matches!(self.output.last(), Some(InlineAtom::Break)) {
            self.output.push(InlineAtom::Break);
        }
    }
}
