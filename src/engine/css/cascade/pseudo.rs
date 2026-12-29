//! Generated pseudo-element cascade and box-tree materialization.

use super::*;

#[derive(Default)]
pub(super) struct PseudoChanges {
    pub layout_changed: bool,
    pub paint_changed: bool,
}

impl PseudoChanges {
    /// Matching a rule is not a geometry change. Compare materialized boxes as well as
    /// their resolved text: attr() content can change without a computed-style change.
    fn include_box(
        &mut self,
        previous: Option<(&ComputedStyle, &str)>,
        current: Option<(&ComputedStyle, &str)>,
    ) {
        match (previous, current) {
            (Some((style, text)), Some((current, current_text))) => {
                let text_changed = text != current_text;
                self.layout_changed |= text_changed || !style.layout_equivalent(current);
                // Generated paint has no complete retained source ownership yet.
                self.paint_changed |=
                    text_changed || (style != current && !style.differs_only_in_variables(current));
            }
            (None, None) => {}
            _ => {
                self.layout_changed = true;
                self.paint_changed = true;
            }
        }
    }
}

impl StyleSet {
    pub(crate) fn placeholder_color(&self, origin: &NodeRef, backdrop: Color) -> Color {
        let style = self
            .compute_pseudo_style(origin, PseudoElement::Placeholder, self.get(origin))
            .0;
        let mut color = style.color;
        color.alpha = (f32::from(color.alpha) * style.opacity).round() as u8;
        color.composite_over(backdrop)
    }

    pub(crate) fn generated_pseudo(
        &self,
        origin: &NodeRef,
        pseudo: PseudoElement,
    ) -> Option<NodeRef> {
        self.generated_nodes.get(&(origin.id(), pseudo)).cloned()
    }

    /// The styles of `origin`'s generated `::before` and `::after` boxes. Their images
    /// (`background-image`, `mask-image`) are fetched like the origin's own.
    pub(crate) fn generated_box_styles(
        &self,
        origin: NodeId,
    ) -> impl Iterator<Item = &ComputedStyle> {
        [PseudoElement::Before, PseudoElement::After]
            .into_iter()
            .filter_map(move |pseudo| self.generated_nodes.get(&(origin, pseudo)))
            .filter_map(|node| self.generated_styles.get(&node.id()).map(Arc::as_ref))
    }

    /// Every generated box's style, alongside `styles` for the document's own nodes.
    pub(crate) fn generated_style_values(&self) -> impl Iterator<Item = &ComputedStyle> {
        self.generated_styles.values().map(Arc::as_ref)
    }

    pub(crate) fn computed_style_for_pseudo(
        &mut self,
        origin: &NodeRef,
        pseudo: PseudoElement,
    ) -> Option<&ComputedStyle> {
        self.computed_style_for_node(origin)?;
        if !self.pseudo_styles.contains_key(&(origin.id(), pseudo)) {
            let origin_style = self.styles.get(&origin.id())?.clone();
            let style = self.compute_pseudo_style(origin, pseudo, &origin_style).0;
            self.install_pseudo(origin, pseudo, Arc::new(style));
        }
        self.pseudo_styles
            .get(&(origin.id(), pseudo))
            .map(Arc::as_ref)
    }

    /// Brings `origin`'s generated pseudo-elements up to date with its style, which the caller
    /// has already stored. Reading it from the store lets the caller move a new style in.
    pub(super) fn sync_generated_pseudos(&mut self, origin: &NodeRef) -> PseudoChanges {
        self.sync_generated_pseudos_shared(origin, None)
    }

    /// Like [`Self::sync_generated_pseudos`], reusing the generated styles of the element
    /// `origin` shared its style with in this traversal where the same rules apply.
    pub(super) fn sync_generated_pseudos_shared(
        &mut self,
        origin: &NodeRef,
        mut source: Option<(&mut sharing::SharingCache, &NodeRef)>,
    ) -> PseudoChanges {
        let mut changes = PseudoChanges::default();
        if origin.element().is_none() {
            return changes;
        }
        if origin.attr("placeholder").is_some() {
            self.sync_placeholder(origin, &mut changes);
        }
        for pseudo in [PseudoElement::Before, PseudoElement::After] {
            let key = (origin.id(), pseudo);
            let previous = self.generated_nodes.get(&key).and_then(|node| {
                self.generated_styles
                    .get(&node.id())
                    .map(|style| (style.clone(), node.text_content()))
            });
            let shared = source.as_mut().and_then(|(cache, source)| {
                self.shared_pseudo_style(cache, origin, source, pseudo)
            });
            #[cfg(debug_assertions)]
            if let Some(style) = &shared {
                assert_eq!(
                    style.as_deref(),
                    self.generated_pseudo_style(origin, pseudo).as_deref(),
                    "shared {pseudo:?} style differs from a full cascade"
                );
            }
            match shared.unwrap_or_else(|| self.generated_pseudo_style(origin, pseudo)) {
                Some(style) => self.install_pseudo(origin, pseudo, style),
                None => self.remove_pseudo(origin.id(), pseudo),
            }
            let current = self.generated_nodes.get(&key).map(|node| {
                let style = &self.generated_styles[&node.id()];
                (style, node.text_content())
            });
            changes.include_box(
                previous.as_ref().map(|(style, text)| (&**style, &**text)),
                current.as_ref().map(|(style, text)| (&***style, &**text)),
            );
        }
        changes
    }

    fn sync_placeholder(&mut self, origin: &NodeRef, changes: &mut PseudoChanges) {
        let key = (origin.id(), PseudoElement::Placeholder);
        let style = self
            .compute_pseudo_style(origin, key.1, &self.styles[&origin.id()])
            .0;
        // A retained control owns the placeholder paint, not a generated child box.
        let changed = self.pseudo_styles.get(&key).map(Arc::as_ref) != Some(&style);
        changes.layout_changed |= changed;
        changes.paint_changed |= changed;
        self.pseudo_styles.insert(key, Arc::new(style));
    }

    /// `origin`'s `pseudo` style, or `None` when no rule generates it. Most elements have no
    /// generated-content rule: resolve inheritance and values only for matching rules, while
    /// explicit CSSOM queries still compute initial and inherited values.
    fn generated_pseudo_style(
        &self,
        origin: &NodeRef,
        pseudo: PseudoElement,
    ) -> Option<Arc<ComputedStyle>> {
        let matching = self.matching_rules(origin, Some(pseudo));
        (!matching.is_empty()).then(|| {
            let parent = &self.styles[&origin.id()];
            let cascade =
                || self.compute_pseudo_style_from_rules(origin, pseudo, parent, &matching);
            if self.is_rememberable(origin) {
                self.remembered_style(origin, Some(pseudo), parent, &matching, cascade)
            } else {
                Arc::new(cascade())
            }
        })
    }

    pub(super) fn remove_generated_pseudos(&mut self, origins: &HashSet<NodeId>) -> bool {
        let mut removed = false;
        for &origin in origins {
            for pseudo in [
                PseudoElement::Before,
                PseudoElement::After,
                PseudoElement::Placeholder,
            ] {
                removed |= self.pseudo_styles.contains_key(&(origin, pseudo));
                self.remove_pseudo(origin, pseudo);
            }
        }
        removed
    }

    fn compute_pseudo_style(
        &self,
        origin: &NodeRef,
        pseudo: PseudoElement,
        origin_style: &ComputedStyle,
    ) -> (ComputedStyle, bool) {
        let matching = self.matching_rules(origin, Some(pseudo));
        (
            self.compute_pseudo_style_from_rules(origin, pseudo, origin_style, &matching),
            !matching.is_empty(),
        )
    }

    fn compute_pseudo_style_from_rules(
        &self,
        origin: &NodeRef,
        pseudo: PseudoElement,
        origin_style: &ComputedStyle,
        matching: &[&Rule],
    ) -> ComputedStyle {
        let (mut style, uses_viewport) = style_reads::reads_viewport(|| {
            self.compute_pseudo_style_reading(origin, pseudo, origin_style, matching)
        });
        style.uses_viewport = uses_viewport;
        style
    }

    fn compute_pseudo_style_reading(
        &self,
        origin: &NodeRef,
        pseudo: PseudoElement,
        origin_style: &ComputedStyle,
        matching: &[&Rule],
    ) -> ComputedStyle {
        // Tree-abiding pseudo-elements inherit from their originating element and otherwise use
        // initial values. They do not receive element UA defaults, presentational hints, or the
        // originating element's inline style.
        // https://drafts.csswg.org/css-pseudo/#treelike
        let mut style = ComputedStyle::inherit_from(Some(origin_style));
        style.reset_borders();
        style.root_font_size = origin_style.root_font_size;
        // UA placeholder color is separate from the entered text; author declarations
        // (including currentColor and custom properties) still participate in the cascade.
        if pseudo == PseudoElement::Placeholder {
            style.color = Color::rgb(117, 117, 117);
        }
        let lower_origin = self
            .may_read_revert_origin(origin, &style, matching, [&[], &[], &[]])
            .then(|| style.clone());
        self.apply_author_cascade(
            &mut style,
            AuthorCascadeInput {
                node: origin,
                parent: Some(origin_style),
                lower_origin: lower_origin.as_ref().unwrap_or(&*self.revert_placeholder),
                matching,
                inline_declarations: &[],
                animation_declarations: &[],
                transition_declarations: &[],
                element_presentation: false,
            },
        );
        // Generated pseudo-elements are flex/grid items just like real children. CSS Display
        // blockifies their outer display type at computed-value time, including nonexistent
        // pseudos queried through getComputedStyle.
        if matches!(
            origin_style.display,
            Display::Flex | Display::InlineFlex | Display::Grid
        ) {
            style.display = match style.display {
                Display::Inline => Display::Block,
                Display::InlineBlock => Display::Block,
                Display::InlineFlex => Display::Flex,
                display => display,
            };
        }
        style.resolve_relative_units(
            self.viewport_width,
            self.viewport_height,
            style.root_font_size,
        );
        if matches!(style.position, Position::Absolute | Position::Fixed) {
            style.float = Float::None;
        }
        style.blockify_float();
        style.resolve_line_height(self.viewport_width, self.viewport_height);
        style.effective_zoom = zoom::combine(origin_style.effective_zoom, style.zoom);
        style.snap_border_widths(self.resolution_dppx * style.effective_zoom);
        style.resolve_current_colors();
        style
    }

    fn install_pseudo(
        &mut self,
        origin: &NodeRef,
        pseudo: PseudoElement,
        style: Arc<ComputedStyle>,
    ) {
        let key = (origin.id(), pseudo);
        let generates = pseudo != PseudoElement::Placeholder
            && style.generated_content.generates_box()
            && style.display != Display::None
            && origin_accepts_generated_children(origin)
            && self
                .styles
                .get(&origin.id())
                .is_none_or(|origin_style| origin_style.display != Display::None);
        self.pseudo_styles.insert(key, Arc::clone(&style));
        if !generates {
            if let Some(node) = self.generated_nodes.remove(&key) {
                self.remove_generated_node_styles(&node);
            }
            return;
        }

        let contents = style.generated_content.text_for(origin);
        let node = self
            .generated_nodes
            .entry(key)
            .or_insert_with(|| {
                Node::create_generated_pseudo_for(origin, pseudo.tag_name(), &contents)
            })
            .clone();
        Node::replace_generated_pseudo_text(&node, &contents);
        if let Some(text) = node.children.borrow().first() {
            self.generated_styles.insert(
                text.id(),
                Arc::new(ComputedStyle::inherit_from(Some(&style))),
            );
        }
        self.generated_styles.insert(node.id(), style);
    }

    fn remove_pseudo(&mut self, origin: NodeId, pseudo: PseudoElement) {
        self.pseudo_styles.remove(&(origin, pseudo));
        if let Some(node) = self.generated_nodes.remove(&(origin, pseudo)) {
            self.remove_generated_node_styles(&node);
        }
    }

    fn remove_generated_node_styles(&mut self, node: &NodeRef) {
        self.generated_styles.remove(&node.id());
        for child in node.children.borrow().iter() {
            self.generated_styles.remove(&child.id());
        }
    }
}

impl PseudoElement {
    pub(super) fn tag_name(self) -> &'static str {
        match self {
            Self::Before => "breeze-pseudo-before",
            Self::After => "breeze-pseudo-after",
            Self::Placeholder => unreachable!("placeholder is painted by its control"),
        }
    }
}

fn origin_accepts_generated_children(origin: &NodeRef) -> bool {
    !matches!(
        origin.tag_name(),
        Some(
            "area"
                | "base"
                | "br"
                | "canvas"
                | "embed"
                | "hr"
                | "iframe"
                | "img"
                | "input"
                | "link"
                | "meta"
                | "object"
                | "source"
                | "track"
                | "video"
                | "wbr"
        )
    )
}
