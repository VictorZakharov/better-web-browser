//! Immutable compiled-rule sharing between a document's independent style consumers.
use super::*;
use crate::engine::css::layers::{LayerPath, import_owner_path};
use crate::engine::css::media::{
    MediaEnvironment,
    answers::{MediaAnswers, Recording},
};
use crate::engine::css::rule_index::RuleIndex;
use std::rc::Rc;

mod animations;
mod attribute_dependencies;
mod child_list_invalidation;
mod class_invalidation;
mod dependencies;
pub(crate) use dependencies::AppendedChildDependencies;
mod direction_roots;
mod fonts;
pub(crate) use fonts::RulesIdentity;
mod has_anchors;
pub(super) use has_anchors::HasResults;
mod invalidation;
mod owners;
mod parsed;
mod previous_sibling;
#[cfg(test)]
mod rebuild_tests;
mod registry;
mod subject_keys;
mod transitions;

#[derive(Debug, PartialEq, Eq, Hash)]
struct SheetInput {
    source: String,
    base_url: String,
    scope: RuleScope,
    implicit_scope_root: Option<NodeId>,
    layer_prefix: LayerPath,
    import_scope_prefixes: Vec<String>,
    declared_layer: Option<LayerPath>,
}

#[derive(Debug, Default)]
pub(super) struct CompiledRules {
    pub(super) rules: Vec<Rule>,
    transition_rule_indices: Vec<usize>,
    transition_index: RuleIndex,
    attribute_dependencies: attribute_dependencies::AttributeDependencies,
    transition_setting_dependencies: attribute_dependencies::AttributeDependencies,
    potential_transition_rule_indices: Vec<usize>,
    potential_transition_index: RuleIndex,
    animation_index: RuleIndex,
    keyframes: Vec<crate::engine::css::stylesheet::keyframes::KeyframeDefinition>,
    font_faces: Vec<crate::engine::font::WebFontFace>,
    scope_parents: std::collections::HashMap<NodeId, Option<NodeId>>,
    pub(super) index: RuleIndex,
    pub(super) nonlocal_dependencies: dependencies::NonlocalDependencies,
    pub(super) cross_tree_or_scoped: bool,
    pub(super) sharing: super::sharing::SharingTables,
    class_invalidation: class_invalidation::ClassInvalidation,
    child_list_invalidation: child_list_invalidation::ChildListInvalidation,
    inputs: Vec<Rc<SheetInput>>,
    parsed: Vec<Rc<parsed::ParsedSheet>>,
    environment: Option<MediaEnvironment>,
    media_answers: MediaAnswers,
}

impl CompiledRules {
    /// The rules of `inputs` with every index over them, reusing `previous`'s parsed sheets.
    /// The caller adds the scope parents and media answers it collected.
    fn compile(
        mut inputs: Vec<Rc<SheetInput>>,
        environment: MediaEnvironment,
        previous: Option<&Self>,
    ) -> Self {
        use attribute_dependencies::AttributeDependencies;
        let (rules, parsed) = parsed::assemble(&mut inputs, environment, previous);
        let cross_tree_or_scoped = dependencies::cross_tree_or_scoped(&rules);
        let transitions = transitions::rule_indices(&rules);
        let potential_transitions = transitions::potential_rule_indices(&rules, &transitions);
        Self {
            index: RuleIndex::new(&rules),
            animation_index: RuleIndex::for_indices(&rules, &animations::rule_indices(&rules)),
            transition_index: RuleIndex::for_indices(&rules, &transitions),
            potential_transition_index: RuleIndex::for_indices(&rules, &potential_transitions),
            attribute_dependencies: AttributeDependencies::for_rules(&rules),
            transition_setting_dependencies: AttributeDependencies::for_indices(
                &rules,
                &transitions,
            ),
            transition_rule_indices: transitions,
            potential_transition_rule_indices: potential_transitions,
            keyframes: animations::collect(&inputs, &parsed, environment),
            font_faces: fonts::collect(&inputs, &parsed, environment),
            nonlocal_dependencies: dependencies::NonlocalDependencies::for_rules(&rules),
            class_invalidation: class_invalidation::ClassInvalidation::for_rules(
                &rules,
                cross_tree_or_scoped,
            ),
            child_list_invalidation: child_list_invalidation::ChildListInvalidation::for_rules(
                &rules,
                cross_tree_or_scoped,
            ),
            cross_tree_or_scoped,
            rules,
            inputs,
            parsed,
            environment: Some(environment),
            ..Self::default()
        }
    }

    /// Whether collecting the same sources in `environment` would give these rules.
    fn serves(&self, environment: MediaEnvironment) -> bool {
        self.environment.is_some_and(|own| {
            own == environment
                || (own.resolution_dppx == environment.resolution_dppx
                    && self.media_answers.hold_in(environment))
        })
    }

    /// Whether `environment` is another viewport size and nothing else, which can only change
    /// the rules that apply, not what one of them declares.
    fn differs_in_size(&self, environment: MediaEnvironment) -> bool {
        self.environment.is_some_and(|own| {
            own.with_viewport(environment.viewport_width, environment.viewport_height)
                == environment
        })
    }
}

impl StyleSet {
    /// Replaces the rules and returns the ones they replace. A window that enters and leaves full
    /// screen goes back and forth between two sizes; when they answer media queries differently,
    /// keeping the last rules of the other size saves reading every sheet again each time.
    fn use_rules(&mut self, compiled: Rc<CompiledRules>) -> Rc<CompiledRules> {
        let previous = std::mem::replace(&mut self.compiled, compiled);
        if !Rc::ptr_eq(&previous, &self.compiled) {
            self.other_size =
                (previous.inputs == self.compiled.inputs).then(|| Rc::clone(&previous));
        }
        previous
    }

    fn is_for_viewport(&self, environment: MediaEnvironment) -> bool {
        self.viewport_width == environment.viewport_width
            && self.viewport_height == environment.viewport_height
            && self.resolution_dppx == environment.resolution_dppx
    }

    /// Recompute every element after rule changes while retaining previous values for exact
    /// equality checks and generated-box reconciliation. No old rule matches are reused.
    pub(crate) fn rebuild_rules_for_media_environment(
        &mut self,
        dom: &Dom,
        base_url: &str,
        external_stylesheets: &[crate::engine::css::StylesheetSource],
        environment: MediaEnvironment,
        removed_nodes: &[NodeId],
    ) -> StyleRefreshStats {
        let viewport_changed = !self.is_for_viewport(environment);
        let (removed_styles, removed_generated) = self.prune_uncomposed_styles(dom);
        self.use_rules(collect(
            &dom.document,
            base_url,
            external_stylesheets,
            environment,
        ));
        // Remembered results follow the previous rules' anchor order.
        self.has_results.clear();
        self.document_base_url = base_url.to_string();
        self.viewport_width = environment.viewport_width;
        self.viewport_height = environment.viewport_height;
        self.resolution_dppx = environment.resolution_dppx;
        let mut stats = self.refresh_subtrees(
            &dom.document,
            std::slice::from_ref(&dom.document),
            removed_nodes,
        );
        stats.removed_styles += removed_styles;
        // Auto/percentage used sizes can change with the containing viewport even when every
        // computed style remains equal. A stylesheet equality check cannot suppress that layout.
        stats.layout_changed |= viewport_changed || removed_styles != 0 || removed_generated;
        stats.non_deferable_paint_changes |=
            viewport_changed || removed_styles != 0 || removed_generated;
        stats.full_rebuild = true;
        stats
    }
}

pub(super) fn collect(
    document: &NodeRef,
    document_base_url: &str,
    external_stylesheets: &[crate::engine::css::StylesheetSource],
    environment: MediaEnvironment,
) -> Rc<CompiledRules> {
    let recording = Recording::start();
    let mut inputs = Vec::new();
    let append_tree = |root: &NodeRef, scope, inputs: &mut Vec<SheetInput>| {
        owners::append(
            root,
            document_base_url,
            external_stylesheets,
            environment,
            inputs,
            scope,
        );
        if matches!(scope, RuleScope::Document) {
            append_unowned(root, external_stylesheets, environment, inputs);
        }
        append_adopted(root, environment, inputs, scope);
    };
    append_tree(document, RuleScope::Document, &mut inputs);
    let mut scope_parents = std::collections::HashMap::new();
    for shadow in Node::shadow_including_descendants(document)
        .filter(|node| matches!(node.data, NodeData::ShadowRoot(_)))
    {
        if let Some(host) = shadow.shadow_host() {
            let parent = Node::tree_root(&host);
            scope_parents.insert(shadow.id(), parent.shadow_host().map(|_| parent.id()));
        }
        append_tree(&shadow, RuleScope::Shadow(shadow.id()), &mut inputs);
    }
    let inputs = inputs.into_iter().map(Rc::new).collect::<Vec<_>>();
    let candidates = registry::candidates(document.id());
    if let Some(cached) = candidates.iter().find(|cached| {
        cached.inputs == inputs
            && cached.serves(environment)
            // Empty shadow roots must not force static pages into full rule rebuilds.
            // Scope ancestry is only observed when a keyframe definition can be referenced.
            && (cached.keyframes.is_empty() || cached.scope_parents == scope_parents)
    }) {
        registry::remember(document.id(), cached);
        return Rc::clone(cached);
    }
    let serving = candidates.iter().find(|set| set.serves(environment));
    let previous = serving.or(candidates.first()).map(Rc::as_ref);
    let mut compiled = CompiledRules::compile(inputs, environment, previous);
    compiled.scope_parents = scope_parents;
    compiled.media_answers = recording.finish();
    if let Some(previous) = serving {
        // Sheets that were not parsed again asked their queries when they were.
        compiled.media_answers.merge(&previous.media_answers);
    }
    let compiled = Rc::new(compiled);
    registry::remember(document.id(), &compiled);
    compiled
}

/// Appends the document's sheets that no element owns.
fn append_unowned(
    document: &NodeRef,
    external_stylesheets: &[crate::engine::css::StylesheetSource],
    environment: MediaEnvironment,
    inputs: &mut Vec<SheetInput>,
) {
    let unowned = external_stylesheets
        .iter()
        .filter(|source| source.owner_url.is_none());
    for source in unowned {
        let imports = crate::engine::css::imports::expand(
            &source.base_url,
            &source.imports,
            external_stylesheets,
            environment,
        );
        let sheet = SheetInput::new(
            source.source.clone(),
            source.base_url.clone(),
            RuleScope::Document,
            default_scope_root(document),
        );
        append_with_imports(inputs, imports, sheet);
    }
}

/// Appends `sheet` after the sheets and layer names it imports.
fn append_with_imports(
    inputs: &mut Vec<SheetInput>,
    imports: crate::engine::css::imports::Expansion<'_>,
    sheet: SheetInput,
) {
    let owner = inputs.len() as u32;
    let scope = sheet.scope;
    let marker =
        |layer: LayerPath| SheetInput::layer_marker(import_owner_path(&layer, owner), scope);
    let mut declarations = imports.layer_declarations.into_iter().peekable();
    for (index, imported) in imports.sheets.into_iter().enumerate() {
        while let Some((_, layer)) = declarations.next_if(|(at, _)| *at == index) {
            inputs.push(marker(layer));
        }
        let mut input = SheetInput::new(
            imported.source.clone(),
            imported.base_url.clone(),
            scope,
            sheet.implicit_scope_root,
        );
        input.layer_prefix = import_owner_path(&imported.layer_prefix, owner);
        input.import_scope_prefixes = imported.scope_prefixes;
        inputs.push(input);
    }
    inputs.extend(declarations.map(|(_, layer)| marker(layer)));
    inputs.push(sheet);
}

fn append_adopted(
    root: &NodeRef,
    environment: MediaEnvironment,
    inputs: &mut Vec<SheetInput>,
    scope: RuleScope,
) {
    let implicit_scope_root = default_scope_root(root);
    for sheet in root.adopted_stylesheets() {
        if !sheet.media.trim().is_empty()
            && !media::media_matches_for_environment(&sheet.media, environment)
        {
            continue;
        }
        inputs.push(SheetInput::new(
            sheet.source,
            sheet.base_url,
            scope,
            implicit_scope_root,
        ));
    }
}

impl SheetInput {
    fn new(
        source: String,
        base_url: String,
        scope: RuleScope,
        implicit_scope_root: Option<NodeId>,
    ) -> Self {
        Self {
            source,
            base_url,
            scope,
            implicit_scope_root,
            layer_prefix: Vec::new(),
            import_scope_prefixes: Vec::new(),
            declared_layer: None,
        }
    }

    fn layer_marker(path: LayerPath, scope: RuleScope) -> Self {
        Self {
            declared_layer: Some(path),
            ..Self::new(String::new(), String::new(), scope, None)
        }
    }
}

fn default_scope_root(root: &NodeRef) -> Option<NodeId> {
    // CSS Cascade 6 §3.5.4 uses the containing node-tree root when a sheet has no
    // owner parent. For a document-adopted sheet this is the Document node, not html.
    root.shadow_host().map(|host| host.id()).or(Some(root.id()))
}

#[cfg(test)]
mod tests;
