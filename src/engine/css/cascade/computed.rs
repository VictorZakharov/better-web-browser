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
        if matches!(&node.data, NodeData::Text(_) | NodeData::Cdata(_)) {
            decorate_text(&mut style, parent);
        }
        style.reset_borders();
        style.root_font_size = root_font_size_for(&self.styles, node, parent);
        user_agent::apply_user_agent_defaults(node, &mut style, parent);
        let declared = |text: Option<String>| {
            text.map(|text| parse_declarations(&text))
                .unwrap_or_default()
        };
        let inline_declarations = declared(node.attr("style"));
        let animation_declarations = declared(node.animation_style().filter(|_| effects));
        let transition_declarations = declared(node.transition_style().filter(|_| effects));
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
        self.finish_style(node, parent, &mut style);
        style
    }

    /// Resolves what depends on the winning declarations of several properties.
    fn finish_style(
        &self,
        node: &NodeRef,
        parent: Option<&ComputedStyle>,
        style: &mut ComputedStyle,
    ) {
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
            style,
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

/// Anonymous text runs receive their direct decorating box's underline,
/// not an inherited CSS property on descendant elements. display:contents
/// has no decorating box. General ancestor-box propagation is separate.
/// https://www.w3.org/TR/css-text-decor-3/#line-decoration
fn decorate_text(style: &mut ComputedStyle, parent: Option<&ComputedStyle>) {
    let decorating = parent.filter(|parent| {
        !matches!(parent.display, Display::Contents | Display::None)
            && parent.text_decoration_underline
    });
    style.text_decoration_underline = decorating.is_some();
    if let Some(parent) = decorating {
        style.text_decoration = parent.text_decoration;
    }
}
