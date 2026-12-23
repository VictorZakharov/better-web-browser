//! Incremental `getComputedStyle` cache maintenance inside a retained realm.

use super::*;

mod animations;
mod effects;
mod incremental;
pub(super) mod inline_transitions;
mod viewport;
pub(super) use incremental::ScriptStyleChanges;

#[cfg(test)]
mod source_order;

impl ScriptRuntime {
    pub(crate) fn set_loaded_font_urls(&mut self, fonts: &[crate::engine::WebFont]) {
        let mut host = self.host.borrow_mut();
        host.font_environment.loading_changed();
        host.loaded_web_fonts = fonts
            .iter()
            .take(crate::limits::MAX_WEB_FONTS)
            .cloned()
            .collect();
        let loaded_css_font_urls = fonts
            .iter()
            .filter(|font| font.script_source_id.is_none())
            .map(|font| font.source_url.clone())
            .collect();
        if host.loaded_css_font_urls != loaded_css_font_urls {
            host.loaded_css_font_urls = loaded_css_font_urls;
            host.invalidate_font_layout();
        }
    }
}

impl HostState {
    /// Whether no element's style can depend on this change. Counters and labels are rewritten
    /// all the time, and looking for animations again takes a walk of the document.
    pub(super) fn keeps_every_style(
        &self,
        target: Option<&NodeRef>,
        kind: MutationKind<'_>,
        stays_filled: bool,
    ) -> bool {
        !render_invalidation::rebuilds_style_rules(target, kind)
            && self
                .computed_styles
                .as_ref()
                .is_some_and(|(_, styles)| !styles.mutation_can_affect_style(kind, stays_filled))
    }

    pub(super) fn style_rules_identity(&mut self) -> crate::engine::css::cascade::RulesIdentity {
        let (version, styles) = self.take_computed_styles();
        let identity = styles.rules_identity();
        self.computed_styles = Some((version, styles));
        identity
    }

    pub(super) fn document_font_faces(&mut self) -> Vec<crate::engine::font::WebFontFace> {
        let (version, styles) = self.take_computed_styles();
        let faces = styles.document_font_faces();
        self.computed_styles = Some((version, styles));
        faces
    }

    pub(super) fn transition_rule_candidate(
        &mut self,
        node: &NodeRef,
        name: &str,
        next_value: &str,
    ) -> bool {
        let (version, styles) = self.take_computed_styles();
        let possible = styles.may_transition_on_attribute(node, name, next_value);
        self.computed_styles = Some((version, styles));
        possible
    }

    pub(super) fn invalidate_style_rules_for_mutation(
        &mut self,
        target: Option<&NodeRef>,
        kind: MutationKind<'_>,
    ) {
        // Invalidate at the mutation, not from the renderer's accumulated dirty flag:
        // that flag can remain set after a script query has already rebuilt its rules.
        if render_invalidation::rebuilds_style_rules(target, kind) {
            if let Some(target) = target
                && matches!(
                    kind,
                    MutationKind::Attribute("title" | "rel" | "type" | "disabled")
                )
            {
                Node::stylesheet_subtree_inserted(target);
            }
            self.computed_styles = None;
            self.offset_parent_styles = None;
        }
    }

    pub(super) fn replace_document_stylesheets(
        &mut self,
        stylesheets: &[crate::engine::css::StylesheetSource],
    ) {
        // Source order breaks otherwise equal cascade ties, including repeated source URLs.
        // Preserve the owning Page's sequence for layout, computed style, and offsetParent.
        // https://www.w3.org/TR/css-cascade-3/#cascade-order
        if self.stylesheet_sources.as_slice() != stylesheets {
            self.css_animation_revision = self.css_animation_revision.wrapping_add(1);
            self.stylesheet_sources = stylesheets.to_vec();
            // Resource completion can change the cascade without a DOM mutation.
            if let Some((_, styles)) = self
                .computed_styles
                .as_ref()
                .or(self.offset_parent_styles.as_ref())
            {
                self.previous_rules = Some(styles.retain_rule_compilation());
            }
            self.computed_styles = None;
            self.offset_parent_styles = None;
            self.layout_geometry_initialized = false;
            // No DOM node changed. The layout flush rebuilds its rules from the new sources,
            // and its rule diff restyles what the changed rules can reach; a document root
            // would recompute every style instead, including a snapshot already started from
            // the page's styles for these sources.
            self.pending_layout_invalidation
                .record(&self.document, None, MutationKind::Stylesheet);
        }
    }

    fn document_style_set(&self) -> StyleSet {
        StyleSet::for_computed_style_for_media_environment(
            &self.document,
            &self.document_url,
            &self.stylesheet_sources,
            self.media_environment,
        )
        .without_visited_link_colors()
    }
    pub(super) fn offset_parent(&mut self, node: &NodeRef) -> Option<NodeRef> {
        if !self.is_connected(node) || node.element().is_none() || node.tag_name() == Some("body") {
            return None;
        }
        let (version, mut styles) = self.take_offset_parent_styles();
        let parent = (|| {
            let target = styles.computed_style_for_node(node)?.clone();
            if target.display == crate::engine::css::Display::None {
                return None;
            }
            let mut relative_zoom = crate::engine::css::zoom::factor(target.zoom);
            let mut ancestor = Node::composed_parent(node);
            while let Some(candidate) = ancestor {
                ancestor = Node::composed_parent(&candidate);
                if candidate.element().is_none() {
                    continue;
                }
                let style = styles.computed_style_for_node(&candidate)?.clone();
                if style.display == crate::engine::css::Display::None {
                    return None;
                }
                if relative_zoom != 1.0 {
                    return Some(candidate);
                }
                relative_zoom *= crate::engine::css::zoom::factor(style.zoom);
                let fixed_containing_block = style.establishes_fixed_position_containing_block();
                if target.position == crate::engine::css::Position::Fixed {
                    if fixed_containing_block {
                        return Some(candidate);
                    }
                    continue;
                }
                if style.position != crate::engine::css::Position::Static || fixed_containing_block
                {
                    return Some(candidate);
                }
                if candidate.tag_name() == Some("body")
                    || (target.position == crate::engine::css::Position::Static
                        && matches!(candidate.tag_name(), Some("td" | "th" | "table")))
                {
                    return Some(candidate);
                }
            }
            None
        })();
        self.offset_parent_styles = Some((version, styles));
        parent
    }

    pub(super) fn computed_style_property(
        &mut self,
        node: &NodeRef,
        property: &str,
    ) -> Option<String> {
        self.computed_style_property_for(node, property, None)
    }

    pub(super) fn effective_zoom(&mut self, node: &NodeRef) -> f32 {
        let (version, mut styles) = self.take_computed_styles();
        // Hydration cascades the flat-tree ancestor chain once; subsequent reads reuse it.
        let scale = styles
            .computed_style_for_node(node)
            .map_or(1.0, |style| style.effective_zoom);
        self.computed_styles = Some((version, styles));
        scale
    }

    pub(super) fn computed_style_properties(
        &mut self,
        node: &NodeRef,
        properties: &[String],
    ) -> Vec<String> {
        let (version, mut styles) = self.take_computed_styles();
        let values = styles.computed_style_for_node(node).map_or_else(
            || vec![String::new(); properties.len()],
            |style| {
                properties
                    .iter()
                    .map(|property| resolved_property_value(style, property).unwrap_or_default())
                    .collect()
            },
        );
        self.computed_styles = Some((version, styles));
        values
    }

    pub(super) fn computed_pseudo_style_property(
        &mut self,
        node: &NodeRef,
        property: &str,
        pseudo: crate::engine::css::PseudoElement,
    ) -> Option<String> {
        self.computed_style_property_for(node, property, Some(pseudo))
    }

    fn computed_style_property_for(
        &mut self,
        node: &NodeRef,
        property: &str,
        pseudo: Option<crate::engine::css::PseudoElement>,
    ) -> Option<String> {
        let (version, mut styles) = self.take_computed_styles();
        let value = match pseudo {
            Some(pseudo) => styles
                .computed_style_for_pseudo(node, pseudo)
                .and_then(|style| resolved_property_value(style, property)),
            None => styles
                .computed_style_for_node(node)
                .and_then(|style| resolved_property_value(style, property)),
        };
        self.computed_styles = Some((version, styles));
        value
    }

    fn take_computed_styles(&mut self) -> (u64, StyleSet) {
        self.sync_embedded_viewport();
        self.apply_script_style_changes();
        let version = self.document.document_mutation_version();
        let previous_rules = self.previous_rules.take();
        let styles = match self.computed_styles.take() {
            Some((_, styles)) => styles,
            None => self.document_style_set(),
        };
        drop(previous_rules);
        (version, styles)
    }

    pub(super) fn take_offset_parent_styles(&mut self) -> (u64, StyleSet) {
        self.sync_embedded_viewport();
        self.apply_script_style_changes();
        let version = self.document.document_mutation_version();
        let styles = match self.offset_parent_styles.take() {
            Some((_, styles)) => styles,
            None => self.document_style_set(),
        };
        (version, styles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::dom;

    #[test]
    fn stylesheet_invalidation_is_consumed_by_each_style_cache() {
        let dom = dom::parse("<style>.a {color:red}.b {color:blue}</style><div class=a></div>");
        let target = dom.elements_named("div").next().unwrap();
        let sheet = dom.elements_named("style").next().unwrap();
        let mut state = HostState::new(
            dom.document.clone(),
            "https://example.com/",
            "UTF-8",
            Rc::new(module_loader::WebModuleLoader::new()),
        );
        state.record_mutation(Some(&sheet), MutationKind::Stylesheet);
        assert_eq!(
            state.computed_style_property(&target, "color").as_deref(),
            Some("rgb(255, 0, 0)")
        );
        state.offset_parent(&target);
        target.set_attr("class", "b");
        state.record_mutation(Some(&target), MutationKind::Attribute("class"));
        // Rendering still owes a rule refresh, but script caches have already consumed it.
        assert!(state.pending_invalidation.snapshot(0).rebuild_style_rules);
        assert!(state.computed_styles.is_some());
        assert!(state.offset_parent_styles.is_some());
        assert_eq!(
            state.computed_style_property(&target, "color").as_deref(),
            Some("rgb(0, 0, 255)")
        );
        state.record_mutation(Some(&sheet), MutationKind::CharacterData);
        assert!(state.computed_styles.is_none());
        assert!(state.offset_parent_styles.is_none());
    }

    #[test]
    fn computed_style_includes_downloaded_stylesheet_rules() {
        let dom = dom::parse("<link rel='stylesheet' href='app.css'><div id='target'></div>");
        let target = dom.elements_named("div").next().unwrap();
        let mut state = HostState::new(
            dom.document.clone(),
            "https://example.com/",
            "UTF-8",
            Rc::new(module_loader::WebModuleLoader::new()),
        );
        state.replace_document_stylesheets(&[crate::engine::css::StylesheetSource::injected(
            "https://example.com/app.css",
            "#target { position: absolute; color: #123456 }".into(),
        )]);
        assert_eq!(
            state
                .computed_style_property(&target, "position")
                .as_deref(),
            Some("absolute")
        );
        assert_eq!(
            state.computed_style_property(&target, "color").as_deref(),
            Some("rgb(18, 52, 86)")
        );
        let version = state.document.document_mutation_version();
        state.replace_document_stylesheets(&[crate::engine::css::StylesheetSource::injected(
            "https://example.com/app.css",
            "#target { position: relative; color: #654321 }".into(),
        )]);
        assert_eq!(state.document.document_mutation_version(), version);
        assert_eq!(
            state
                .computed_style_property(&target, "position")
                .as_deref(),
            Some("relative")
        );
        assert_eq!(
            state.computed_style_property(&target, "color").as_deref(),
            Some("rgb(101, 67, 33)")
        );
    }

    #[test]
    fn computed_style_cascades_only_the_requested_ancestor_chain() {
        let markup = format!(
            "<style>.target {{ color: #123456 }}</style><main>{}</main>",
            (0..100)
                .map(|index| format!(
                    "<p class='{}'>{index}</p>",
                    if index == 99 { "target" } else { "" }
                ))
                .collect::<String>()
        );
        let dom = dom::parse(&markup);
        let target = dom
            .elements_named("p")
            .find(|node| node.attr("class").as_deref() == Some("target"))
            .unwrap();
        let mut state = HostState::new(
            dom.document.clone(),
            "https://example.com/",
            "UTF-8",
            Rc::new(module_loader::WebModuleLoader::new()),
        );

        assert_eq!(
            state.computed_style_property(&target, "color").as_deref(),
            Some("rgb(18, 52, 86)")
        );
        let computed = &state.computed_styles.as_ref().unwrap().1.styles;
        assert!(computed.len() < 10, "computed {} styles", computed.len());
    }

    #[test]
    fn offset_parent_reuses_parsed_styles_after_dynamic_class_changes() {
        let dom = dom::parse(
            "<main class='positioned'><span id='first'></span><span id='second'></span></main>",
        );
        let main = dom.elements_named("main").next().unwrap();
        let children = dom.elements_named("span").collect::<Vec<_>>();
        let mut state = HostState::new(
            dom.document.clone(),
            "https://example.com/",
            "UTF-8",
            Rc::new(module_loader::WebModuleLoader::new()),
        );
        state.replace_document_stylesheets(&[crate::engine::css::StylesheetSource::injected(
            "https://example.com/app.css",
            ".positioned { position: relative }".into(),
        )]);

        assert_eq!(
            state.offset_parent(&children[0]).map(|node| node.id()),
            Some(main.id())
        );
        children[1].set_attr("class", "updated");
        state.record_mutation(Some(&children[1]), MutationKind::Attribute("class"));
        assert_eq!(
            state.offset_parent(&children[1]).map(|node| node.id()),
            Some(main.id())
        );
        assert!(state.offset_parent_styles.is_some());
    }
}
