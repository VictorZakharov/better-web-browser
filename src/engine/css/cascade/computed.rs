//! Native computed and underlying styles share one cascade; effects are a separate origin.
use super::*;
use crate::engine::css::selector_match::visited;
use crate::engine::css::transform::motion::CompositedEffects;

impl StyleSet {
    /// The full cascade; `compute_style` reuses an earlier result where it can.
    pub(super) fn cascade_style(
        &self,
        node: &NodeRef,
        parent: Option<&ComputedStyle>,
    ) -> ComputedStyle {
        self.cascade_matching(node, parent, &self.matching_rules(node, None))
    }

    /// The full cascade from rules `matching_rules` already found.
    pub(super) fn cascade_matching(
        &self,
        node: &NodeRef,
        parent: Option<&ComputedStyle>,
        matching: &[&Rule],
    ) -> ComputedStyle {
        let mut style = self.compute_style_with_effects(node, parent, matching, true);
        // The rendering cascade styles a visited link twice; see `selector_match::visited`.
        if self.visited_link_colors && visited::is_visited_link(node, &self.document_base_url) {
            let visited = visited::with_visited_link(node, || {
                let matching = self.matching_rules(node, None);
                self.compute_style_with_effects(node, parent, &matching, true)
            });
            visited::adopt_visited_colors(&mut style, &visited);
        }
        style
    }

    pub(crate) fn underlying_style_for_node(&mut self, node: &NodeRef) -> ComputedStyle {
        let parent = Node::composed_parent(node)
            .and_then(|parent| self.computed_style_for_node(&parent).cloned());
        let matching = self.matching_rules(node, None);
        self.compute_style_with_effects(node, parent.as_ref(), &matching, false)
    }

    fn compute_style_with_effects(
        &self,
        node: &NodeRef,
        parent: Option<&ComputedStyle>,
        matching: &[&Rule],
        effects: bool,
    ) -> ComputedStyle {
        let (mut style, uses_viewport) = style_reads::reads_viewport(|| {
            self.compute_style_reading(node, parent, matching, effects)
        });
        style.uses_viewport = uses_viewport;
        style
    }

    fn compute_style_reading(
        &self,
        node: &NodeRef,
        parent: Option<&ComputedStyle>,
        matching: &[&Rule],
        effects: bool,
    ) -> ComputedStyle {
        let mut style = ComputedStyle::inherit_from(parent);
        // Anonymous text runs receive their direct decorating box's underline,
        // not an inherited CSS property on descendant elements. display:contents
        // has no decorating box. General ancestor-box propagation is separate.
        // https://www.w3.org/TR/css-text-decor-3/#line-decoration
        if matches!(&node.data, NodeData::Text(_) | NodeData::Cdata(_)) {
            style.text_decoration_underline = parent.is_some_and(|parent| {
                !matches!(parent.display, Display::Contents | Display::None)
                    && parent.text_decoration_underline
            });
            if style.text_decoration_underline {
                style.text_decoration = parent
                    .map(|parent| parent.text_decoration)
                    .unwrap_or_default();
            }
        }
        style.root_font_size = root_font_size_for(&self.styles, node, parent);
        user_agent::apply_user_agent_defaults(node, &mut style, parent);
        let inline_declarations = node
            .attr("style")
            .map(|inline| parse_declarations(&inline))
            .unwrap_or_default();
        let animation_declarations = node
            .animation_style()
            .filter(|_| effects)
            .map(|style| parse_declarations(&style))
            .unwrap_or_default();
        let transition_declarations = node
            .transition_style()
            .filter(|_| effects)
            .map(|text| parse_declarations(&text))
            .unwrap_or_default();
        // The revert origin precedes presentational hints; see `revert_origin`.
        let lower_origin = self
            .may_read_revert_origin(
                node,
                &style,
                matching,
                [
                    &inline_declarations,
                    &animation_declarations,
                    &transition_declarations,
                ],
            )
            .then(|| style.clone());
        // HTML hints precede author rules, including an explicit width/height:auto.
        apply_presentational_hints(node, &mut style);

        self.apply_author_cascade(
            &mut style,
            AuthorCascadeInput {
                node,
                parent,
                lower_origin: lower_origin.as_ref().unwrap_or(&*self.revert_placeholder),
                matching,
                inline_declarations: &inline_declarations,
                animation_declarations: &animation_declarations,
                element_presentation: true,
                transition_declarations: &transition_declarations,
            },
        );
        style.composited = node
            .composited_effects()
            .filter(|_| effects)
            .and_then(|effects| applicable_effects(effects, matching, &inline_declarations));
        style.resolve_relative_units(
            self.viewport_width,
            self.viewport_height,
            style.root_font_size,
        );
        if node.attr("hidden").is_some() || is_hidden_by_html_rendering(node) {
            style.display = Display::None;
        }
        super::user_agent::apply_fullscreen_ua_style(
            node,
            &mut style,
            self.viewport_width,
            self.viewport_height,
        );
        // CSS 2 makes `float` compute to `none` for absolutely positioned boxes. Resolve this
        // after the cascade so the result is independent of declaration source order.
        if matches!(style.position, Position::Absolute | Position::Fixed) {
            style.float = Float::None;
        }
        style.blockify_float();
        style.resolve_line_height(self.viewport_width, self.viewport_height);
        style.effective_zoom = zoom::combine(
            parent.map_or(1.0, |parent| parent.effective_zoom),
            style.zoom,
        );
        style.snap_border_widths(self.resolution_dppx * style.effective_zoom);
        style.resolve_current_colors();
        // Preserve inherited-map identity across incremental recalculation. Otherwise an
        // unchanged ancestor's rebuilt variable map makes every descendant compare a large
        // equivalent map again. Equality is exact; changed values never reuse stale storage.
        if let Some(previous) = self.styles.get(&node_id(node))
            && (Arc::ptr_eq(&previous.custom_properties, &style.custom_properties)
                || previous.custom_properties == style.custom_properties)
        {
            style.custom_properties = Arc::clone(&previous.custom_properties);
        }
        style
    }
}

/// The effects that win over the element's own `!important` declarations.
fn applicable_effects(
    mut effects: Arc<CompositedEffects>,
    matching: &[&Rule],
    inline: &[Declaration],
) -> Option<Arc<CompositedEffects>> {
    let important = matching
        .iter()
        .flat_map(|rule| rule.declarations.iter())
        .chain(inline)
        .filter(|declaration| declaration.important);
    for declaration in important {
        if matches!(
            declaration.name.as_str(),
            "all" | "opacity" | "transform" | "translate" | "rotate" | "scale"
        ) {
            Arc::make_mut(&mut effects).yield_to_important(&declaration.name);
        }
    }
    (!effects.is_empty()).then_some(effects)
}
