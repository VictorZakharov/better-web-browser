//! Normal block flow shares float exclusions with its enclosing formatting context.
use super::super::*;
use super::margins::{MarginProfile, MarginStrut};
use super::sizing::resolve_used_border_box_width;

/// A block container's flow so far: how far down it is, the inline run that is still open, and
/// the bottom margins that can collapse with what comes next.
struct BlockFlow<'a> {
    style: &'a ComputedStyle,
    x: f32,
    y: f32,
    width: f32,
    containing_height: Option<f32>,
    atoms: Vec<InlineAtom>,
    pending_space: fragments::PendingSpace,
    /// One clamp budget for the whole block container: every inline flush shares it, so line
    /// counting survives float and block boundaries.
    clamp: Option<ClampState>,
    adjoining: MarginStrut,
    /// Whether the parent has already taken the margins at the start of its flow.
    absorb_start: bool,
}

/// The space of a block child: beside floats when it establishes its own context.
struct ChildSpace {
    x: f32,
    y: f32,
    width: f32,
    used: Option<UsedInlineSize>,
}

/// A block child's place in the margins that collapse around it.
struct CollapsedStart {
    y: f32,
    before_margin: f32,
    combined: MarginStrut,
    absorbed: bool,
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine::layout) fn layout_block_children(
        &mut self,
        node: &NodeRef,
        x: f32,
        y: f32,
        width: f32,
        containing_height: Option<f32>,
        style: &ComputedStyle,
        parent_profile: MarginProfile,
    ) -> f32 {
        let mut flow = BlockFlow {
            style,
            x,
            y,
            width,
            containing_height,
            atoms: Vec::new(),
            pending_space: None,
            clamp: ClampState::fresh(&TruncationPolicy::for_style(style)),
            adjoining: MarginStrut::default(),
            absorb_start: parent_profile.absorb_start,
        };
        if node.tag_name() == Some("li")
            && style.display == Display::Block
            && style.list_style_type != ListStyleType::None
        {
            flow.atoms.push(list_marker(node, style));
        }
        for child in self.block_formatting_children(node).iter() {
            self.flow_child(&mut flow, child);
        }
        self.flush_inline_run(&mut flow, false);
        if parent_profile.absorb_end {
            flow.y -= flow.adjoining.size();
        }
        flow.y
    }

    fn flow_child(&mut self, flow: &mut BlockFlow<'_>, child: &NodeRef) {
        let style = self.styles.get(child);
        if style.display == Display::None
            || matches!(style.position, Position::Absolute | Position::Fixed)
        {
            return;
        }
        if style.float != Float::None {
            if flow.atoms.is_empty() {
                self.layout_float(child, flow.x, flow.y, flow.width, flow.containing_height);
            } else {
                // Line breaking places a float among inline content (CSS 2.1 §9.5.1).
                flow.atoms.push(InlineAtom::Float {
                    node: child.clone(),
                });
            }
        } else if is_block_level(style.display) {
            self.flush_inline_run(flow, true);
            self.flow_block_child(flow, child, style);
        } else {
            self.collect_inline_root(
                child,
                &mut flow.atoms,
                &mut flow.pending_space,
                true,
                InlineContainingBlock {
                    width: flow.width,
                    height: flow.containing_height,
                },
            );
        }
    }

    /// Lays out the open inline run, if any. `more` says that content follows it.
    fn flush_inline_run(&mut self, flow: &mut BlockFlow<'_>, more: bool) {
        if flow.atoms.is_empty() {
            return;
        }
        let previous_y = flow.y;
        flow.y = self.layout_inline_atoms(
            &flow.atoms,
            flow.x,
            flow.y,
            flow.width,
            flow.style,
            &mut flow.clamp,
            more,
        );
        if flow.y != previous_y {
            flow.adjoining = Default::default();
            flow.absorb_start = false;
        }
        flow.atoms.clear();
        flow.pending_space = None;
    }

    fn flow_block_child(
        &mut self,
        flow: &mut BlockFlow<'_>,
        child: &NodeRef,
        style: &ComputedStyle,
    ) {
        let profile = self.block_margin_profile(child, flow.width);
        let mut margins = style.margin.resolve(flow.width, style.font_size);
        margins.top = profile.top.size();
        margins.bottom = profile.bottom.size();
        let start = flow.collapse_start(style, profile, margins);
        let y = start
            .y
            .max(self.floats.clearance(style.clear, start.y + margins.top) - margins.top);
        let cleared = y != start.y;
        let space = if super::floats::establishes_context(style) {
            self.space_beside_floats(flow, y, child, style, margins)
        } else {
            ChildSpace {
                x: flow.x,
                y,
                width: flow.width,
                used: None,
            }
        };
        flow.y = self
            .layout_block(
                child,
                space.x,
                space.y,
                space.width,
                flow.containing_height,
                space.used,
            )
            .bottom;
        flow.collapse_end(profile, start, cleared);
    }

    fn space_beside_floats(
        &mut self,
        flow: &BlockFlow<'_>,
        y: f32,
        child: &NodeRef,
        style: &ComputedStyle,
        margins: ResolvedEdges,
    ) -> ChildSpace {
        let width = flow.width;
        let insets = style.padding.resolve(width, style.font_size).horizontal()
            + table::resolved_table_borders(child, style, width).horizontal();
        let outer_width = |automatic_width| {
            resolve_used_border_box_width(style, width, insets, margins, automatic_width, None)
                + margins.horizontal()
        };
        let content_minimum = self
            .content_minimum_width(child, style, insets)
            .map_or(0.0, |minimum| minimum + margins.horizontal());
        let needed = if style.width == Length::Auto {
            self.outer_minimum_width(child, style, width, insets)
                .unwrap_or(0.0)
                + margins.horizontal()
        } else {
            outer_width(width).max(content_minimum)
        };
        let (x, y, available) = self.floats.fit(flow.x, y, width, needed.max(0.01), 0.01);
        let sized =
            style.width != Length::Auto || (style.display != Display::Table && available < width);
        ChildSpace {
            x,
            y,
            width: available,
            used: sized.then(|| UsedInlineSize {
                outer: outer_width((available - margins.horizontal()).max(0.0))
                    .max(content_minimum),
                percentage_basis: width,
            }),
        }
    }
}

impl BlockFlow<'_> {
    /// Where a block child starts once its top margin collapses with the margins above it.
    fn collapse_start(
        &self,
        style: &ComputedStyle,
        profile: MarginProfile,
        margins: ResolvedEdges,
    ) -> CollapsedStart {
        let before_margin = self.y - self.adjoining.size();
        let combined = self.adjoining.merge(profile.top);
        let absorbed = self.absorb_start && style.clear == crate::engine::css::Clear::None;
        CollapsedStart {
            y: if absorbed {
                self.y - margins.top
            } else {
                before_margin + combined.size() - margins.top
            },
            before_margin,
            combined,
            absorbed,
        }
    }

    /// Records the margins that the content after a block child can collapse with.
    fn collapse_end(&mut self, profile: MarginProfile, start: CollapsedStart, cleared: bool) {
        if !profile.through || cleared {
            self.adjoining = profile.bottom;
            self.absorb_start = false;
        } else if start.absorbed {
            self.y = start.before_margin;
        } else {
            self.adjoining = start.combined.merge(profile.bottom);
            self.y = start.before_margin + self.adjoining.size();
        }
    }
}

fn list_marker(node: &NodeRef, style: &ComputedStyle) -> InlineAtom {
    InlineAtom::Text {
        text: "• ".into(),
        font: FontSpec::from_style(style),
        color: style.color,
        link: None,
        node_id: None,
        source_node: None,
        color_owner: Some(node.id()),
        source_units: Vec::new(),
        text_transform: TextTransform::None,
        small_caps: false,
        visible: style.visibility,
        preserve_space: false,
        line_height: style.line_height,
        normal_line_height: style.normal_line_height(),
        no_wrap: false,
        breaks: WordBreaks::Never,
    }
}
