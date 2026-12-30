//! Author-origin cascade ordering, including CSS Cascade Level 5 layers.
use super::*;
use std::collections::HashSet;
mod helpers;
mod order;
mod rollback;
use helpers::*;
use rollback::Rollback;

#[derive(Clone, Copy, PartialEq, Eq)]
struct LayerKey {
    band: u8,
    context: u8,
    rank: u32,
}

impl LayerKey {
    /// The origins in cascade order, as `band`. CSS transition origin outranks even important
    /// declarations and animation origin.
    /// https://drafts.csswg.org/css-cascade-5/#cascade-sort
    const NORMAL_RULES: u8 = 0;
    const NORMAL_INLINE: u8 = 1;
    /// Above normal author declarations, below important author.
    const ANIMATIONS: u8 = 2;
    const IMPORTANT_RULES: u8 = 3;
    const IMPORTANT_INLINE: u8 = 4;
    const TRANSITIONS: u8 = 5;

    fn outranks_normal(self) -> bool {
        self.band >= Self::IMPORTANT_RULES
    }
}

struct Cascaded<'a> {
    declaration: &'a Declaration,
    base_url: &'a str,
    layer: LayerKey,
    name_scope: Option<NodeId>,
}

pub(super) struct AuthorCascadeInput<'a> {
    pub(super) node: &'a NodeRef,
    pub(super) parent: Option<&'a ComputedStyle>,
    pub(super) lower_origin: &'a ComputedStyle,
    pub(super) matching: &'a [&'a Rule],
    pub(super) inline_declarations: &'a [Declaration],
    pub(super) animation_declarations: &'a [Declaration],
    pub(super) transition_declarations: &'a [Declaration],
    pub(super) element_presentation: bool,
}

impl StyleSet {
    fn inherited_variables_may_revert_layer(
        &self,
        custom_properties: &Arc<HashMap<String, String>>,
    ) -> bool {
        if let Some((cached, result)) = self.revert_layer_variables.borrow().as_ref()
            && Arc::ptr_eq(cached, custom_properties)
        {
            return *result;
        }
        let result = custom_properties
            .values()
            .any(|value| might_revert_layer(value));
        *self.revert_layer_variables.borrow_mut() = Some((Arc::clone(custom_properties), result));
        result
    }

    pub(super) fn apply_author_cascade(
        &self,
        style: &mut ComputedStyle,
        input: AuthorCascadeInput<'_>,
    ) {
        let cascaded = self.cascaded_declarations(&input);
        // Most pages never use revert-layer. Do not clone a computed style at every layer
        // boundary on their hot style-recalculation path.
        let needs_snapshot = cascaded
            .iter()
            .any(|item| item.declaration.possible_revert_layer);
        let layer_start =
            apply_cascaded_custom_properties(style, &input, &cascaded, needs_snapshot);
        crate::engine::css::variables::resolve_own_custom_properties(
            style,
            cascaded.iter().map(|item| item.declaration),
        );
        let needs_snapshot = needs_snapshot
            || (cascaded.iter().any(|item| item.declaration.may_use_var)
                && self.inherited_variables_may_revert_layer(&style.custom_properties));
        if input.element_presentation {
            let context = self.declaration_context(&input, input.lower_origin, None);
            svg_presentation::apply(input.node, style, context);
        }
        self.apply_cascaded_properties(style, &input, &cascaded, needs_snapshot, layer_start);
    }

    fn declaration_context<'a>(
        &'a self,
        input: &AuthorCascadeInput<'a>,
        layer_start: &'a ComputedStyle,
        item: Option<&Cascaded<'a>>,
    ) -> DeclarationContext<'a> {
        DeclarationContext {
            parent: input.parent,
            lower_origin: input.lower_origin,
            layer_start,
            base_url: item.map_or(self.document_base_url.as_str(), |item| item.base_url),
            viewport_width: self.viewport_width,
            viewport_height: self.viewport_height,
        }
    }

    fn apply_cascaded_properties(
        &self,
        style: &mut ComputedStyle,
        input: &AuthorCascadeInput<'_>,
        cascaded: &[Cascaded<'_>],
        needs_snapshot: bool,
        mut layer_start: Option<ComputedStyle>,
    ) {
        let mut rollback = Rollback::new(style, needs_snapshot);
        let mut important_starts: Vec<(LayerKey, ComputedStyle)> = Vec::new();
        let mut prior_important = Vec::new();
        // Font-relative line height resolves after the cascade. Do not move declarations past
        // later font shorthands or change importance ordering.
        for item in cascaded {
            if let Some(mut baseline) = rollback.enter(item.layer, style) {
                if item.layer.outranks_normal() {
                    for earlier in &prior_important {
                        let earlier: &&Cascaded<'_> = earlier;
                        let start = important_starts
                            .iter()
                            .rev()
                            .find(|(key, _)| *key == earlier.layer)
                            .map_or(input.lower_origin, |(_, start)| start);
                        self.apply_cascaded(&mut baseline, input, earlier, start);
                    }
                    important_starts.push((item.layer, baseline.clone()));
                }
                layer_start = Some(baseline);
            }
            let start = layer_start.as_ref().unwrap_or(input.lower_origin);
            self.apply_cascaded(style, input, item, start);
            if needs_snapshot && item.layer.outranks_normal() {
                prior_important.push(item);
            }
        }
    }

    fn apply_cascaded(
        &self,
        style: &mut ComputedStyle,
        input: &AuthorCascadeInput<'_>,
        item: &Cascaded<'_>,
        layer_start: &ComputedStyle,
    ) {
        crate::engine::css::variables::apply_scoped_declaration(
            style,
            item.declaration,
            self.declaration_context(input, layer_start, Some(item)),
            item.name_scope,
        );
    }
}

/// Resolve custom properties before var() substitution. For important rules the rollback
/// baseline is the normal cascade *before* that layer, plus earlier important layers;
/// the normal declaration in the same layer and all intervening normal layers are ignored.
/// Returns where the last layer started, if layers are tracked.
fn apply_cascaded_custom_properties(
    style: &mut ComputedStyle,
    input: &AuthorCascadeInput<'_>,
    cascaded: &[Cascaded<'_>],
    needs_snapshot: bool,
) -> Option<ComputedStyle> {
    let mut rollback = Rollback::new(style, needs_snapshot);
    let mut important_names: HashSet<String> = HashSet::new();
    let mut layer_start = None;
    for item in cascaded {
        if let Some(mut baseline) = rollback.enter(item.layer, style) {
            if item.layer.outranks_normal() {
                copy_custom_properties(&mut baseline, style, &important_names);
            }
            layer_start = Some(baseline);
        }
        apply_custom_properties(
            style,
            std::slice::from_ref(item.declaration),
            input.parent,
            layer_start.as_ref().unwrap_or(input.lower_origin),
        );
        if item.layer.outranks_normal() && item.declaration.name.starts_with("--") {
            important_names.insert(item.declaration.name.clone());
        }
    }
    layer_start
}

fn copy_custom_properties(
    baseline: &mut ComputedStyle,
    style: &ComputedStyle,
    names: &HashSet<String>,
) {
    for name in names {
        let properties = Arc::make_mut(&mut baseline.custom_properties);
        if let Some(value) = style.custom_properties.get(name).cloned() {
            properties.insert(name.clone(), value);
        } else {
            properties.remove(name);
        }
    }
}
