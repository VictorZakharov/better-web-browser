//! Reuse immutable per-sheet parsing while rebuilding source order and the page rule budget.
use super::*;
use crate::engine::css::layers::{LayerEvent, LayerRegistry, occurrence_path};
#[cfg(test)]
use crate::engine::css::stylesheet::parse_stylesheet_with_rule_budget;
use crate::engine::css::stylesheet::{ParseLog, RuleBlocks, parse_stylesheet_with_layer_events};
use crate::limits::{MAX_CSS_RULES_PER_STYLESHEET, MAX_PAGE_CSS_RULES};

#[derive(Debug)]
pub(super) struct ParsedSheet {
    pub(super) input: Rc<SheetInput>,
    rules: Vec<Rule>,
    events: Vec<LayerEvent>,
    blocks: RuleBlocks,
    keyframes: std::cell::OnceCell<(
        Vec<crate::engine::css::stylesheet::keyframes::KeyframeDefinition>,
        Vec<crate::engine::css::layers::LayerPath>,
    )>,
    font_faces: std::cell::OnceCell<Vec<crate::engine::font::WebFontFace>>,
    // Reaching this budget may have truncated the source; expanding it requires reparsing.
    budget: usize,
}

impl ParsedSheet {
    fn new(
        input: &Rc<SheetInput>,
        rules: Vec<Rule>,
        events: Vec<LayerEvent>,
        blocks: RuleBlocks,
        budget: usize,
    ) -> Self {
        Self {
            input: Rc::clone(input),
            rules,
            events,
            blocks,
            keyframes: std::cell::OnceCell::new(),
            font_faces: std::cell::OnceCell::new(),
            budget,
        }
    }

    fn parse(
        input: &Rc<SheetInput>,
        earlier: Option<&Self>,
        budget: usize,
        environment: MediaEnvironment,
    ) -> Self {
        let mut rules = Vec::new();
        let mut log = ParseLog::after(earlier.map(|sheet| (&sheet.blocks, &*sheet.rules)));
        parse_stylesheet_with_layer_events(
            &input.source,
            &input.base_url,
            environment,
            &mut 0,
            &mut rules,
            input.scope,
            budget,
            input.implicit_scope_root,
            &input.import_scope_prefixes,
            &mut log,
        );
        Self::new(input, rules, log.events, log.blocks, budget)
    }

    /// The sheet as if it had been parsed with a smaller budget.
    fn truncated(&self, input: &Rc<SheetInput>, budget: usize) -> Self {
        let is_last =
            |event: &LayerEvent| matches!(event, LayerEvent::Rule(index) if *index == budget - 1);
        let last = self.events.iter().position(is_last);
        let last = last.expect("parsed rule must have a layer event");
        Self::new(
            input,
            self.rules[..budget].to_vec(),
            self.events[..=last].to_vec(),
            RuleBlocks::default(),
            budget,
        )
    }

    pub(super) fn keyframes(
        &self,
        environment: MediaEnvironment,
    ) -> &(
        Vec<crate::engine::css::stylesheet::keyframes::KeyframeDefinition>,
        Vec<crate::engine::css::layers::LayerPath>,
    ) {
        self.keyframes.get_or_init(|| {
            let collection = crate::engine::css::stylesheet::keyframes::collect_with_layers(
                &self.input.source,
                environment,
                self.input.scope,
            );
            (collection.definitions, collection.layers)
        })
    }

    pub(super) fn font_faces(
        &self,
        environment: MediaEnvironment,
    ) -> &Vec<crate::engine::font::WebFontFace> {
        self.font_faces.get_or_init(|| {
            crate::engine::css::stylesheet::font_faces::collect(
                &self.input.source,
                &self.input.base_url,
                environment,
            )
        })
    }
}

pub(super) fn assemble(
    inputs: &mut [Rc<SheetInput>],
    environment: MediaEnvironment,
    previous: Option<&CompiledRules>,
) -> (Vec<Rule>, Vec<Rc<ParsedSheet>>) {
    assemble_with_limit(inputs, environment, previous, MAX_PAGE_CSS_RULES)
}

fn assemble_with_limit(
    inputs: &mut [Rc<SheetInput>],
    environment: MediaEnvironment,
    previous: Option<&CompiledRules>,
    page_limit: usize,
) -> (Vec<Rule>, Vec<Rc<ParsedSheet>>) {
    let page_limit = page_limit.min(MAX_PAGE_CSS_RULES);
    let mut reusable = ReusableSheets::new(previous, environment);
    let mut assembly = Assembly::default();
    let mut parsed = Vec::new();
    for (occurrence, input) in inputs.iter_mut().enumerate() {
        if let Some(path) = &input.declared_layer {
            assembly.registry(input.scope).declare(path);
            continue;
        }
        let budget = page_limit
            .saturating_sub(assembly.rules.len())
            .min(MAX_CSS_RULES_PER_STYLESHEET);
        if budget == 0 {
            break;
        }
        let sheet = reusable.sheet(input, budget, environment);
        // Canonicalize equal source ownership as well as the parsed rules; later cascades do
        // not retain another full CSS-text copy solely for their whole-set equality check.
        *input = Rc::clone(&sheet.input);
        assembly.append(&sheet, occurrence as u32);
        parsed.push(sheet);
    }
    (assembly.finish(), parsed)
}

/// Sheets of the previous rule set.
struct ReusableSheets<'a> {
    // This lookup borrows the lifetime of live compiled cascades, not a global strong cache.
    // Hash collisions still compare the complete source/base/scope key for equality.
    available: HashMap<Rc<SheetInput>, Rc<ParsedSheet>>,
    // Other media answers select other parts of a sheet, whose rules are mostly the same.
    earlier: HashMap<&'a SheetInput, &'a ParsedSheet>,
}

impl<'a> ReusableSheets<'a> {
    fn new(previous: Option<&'a CompiledRules>, environment: MediaEnvironment) -> Self {
        let mut available = HashMap::<Rc<SheetInput>, Rc<ParsedSheet>>::new();
        let mut earlier = HashMap::new();
        let serves = previous.is_some_and(|set| set.serves(environment));
        for sheet in previous.into_iter().flat_map(|set| &set.parsed) {
            if !serves {
                earlier.entry(&*sheet.input).or_insert(&**sheet);
                continue;
            }
            let entry = available
                .entry(Rc::clone(&sheet.input))
                .or_insert_with(|| Rc::clone(sheet));
            if entry.budget < sheet.budget {
                *entry = Rc::clone(sheet);
            }
        }
        Self { available, earlier }
    }

    fn sheet(
        &mut self,
        input: &Rc<SheetInput>,
        budget: usize,
        environment: MediaEnvironment,
    ) -> Rc<ParsedSheet> {
        let cached = self
            .available
            .get(input)
            .filter(|sheet| sheet.budget >= budget || sheet.rules.len() < sheet.budget);
        if let Some(sheet) = cached {
            return if sheet.rules.len() <= budget {
                Rc::clone(sheet)
            } else {
                Rc::new(sheet.truncated(input, budget))
            };
        }
        let earlier = self.earlier.get(&**input).copied();
        let sheet = Rc::new(ParsedSheet::parse(input, earlier, budget, environment));
        self.available.insert(Rc::clone(input), Rc::clone(&sheet));
        sheet
    }
}

/// The page's rules in cascade order, and the layers they are in.
#[derive(Default)]
struct Assembly {
    rules: Vec<Rule>,
    registries: HashMap<RuleScope, LayerRegistry>,
    /// The layer of each rule, whose rank is known once every sheet was read.
    layers: Vec<Option<(RuleScope, usize)>>,
}

impl Assembly {
    fn registry(&mut self, scope: RuleScope) -> &mut LayerRegistry {
        self.registries.entry(scope).or_default()
    }

    /// Order belongs to an occurrence, not the shared parsed payload: insertion, removal,
    /// reordering and identical repeated sheets must preserve normal cascade tie breaking.
    fn append(&mut self, sheet: &ParsedSheet, occurrence: u32) {
        let input = &sheet.input;
        let registry = self.registries.entry(input.scope).or_default();
        for event in &sheet.events {
            match event {
                LayerEvent::Declare(path) => {
                    registry.declare(&prefixed_path(&input.layer_prefix, path, occurrence));
                }
                LayerEvent::Rule(index) => {
                    let mut rule = sheet.rules[*index].clone();
                    let own = rule.layer.as_deref().unwrap_or(&[]);
                    let path = prefixed_path(&input.layer_prefix, own, occurrence);
                    rule.layer = (!path.is_empty()).then_some(path);
                    rule.order = self.rules.len() as u32;
                    let layer = rule.layer.as_ref().and_then(|path| registry.declare(path));
                    self.layers.push(layer.map(|layer| (input.scope, layer)));
                    self.rules.push(rule);
                }
            }
        }
    }

    fn finish(self) -> Vec<Rule> {
        let Self {
            mut rules,
            registries,
            layers,
        } = self;
        let ranks = registries
            .into_iter()
            .map(|(scope, registry)| (scope, registry.ranks()))
            .collect::<HashMap<_, _>>();
        for (rule, layer) in rules.iter_mut().zip(layers) {
            if let Some((scope, layer)) = layer {
                rule.layer_rank = ranks[&scope][layer];
            }
        }
        rules
    }
}

fn prefixed_path(
    prefix: &[crate::engine::css::layers::LayerSegment],
    local: &[crate::engine::css::layers::LayerSegment],
    occurrence: u32,
) -> crate::engine::css::layers::LayerPath {
    let mut path = prefix.to_vec();
    path.extend(occurrence_path(local, occurrence));
    path
}

#[cfg(test)]
mod tests;
