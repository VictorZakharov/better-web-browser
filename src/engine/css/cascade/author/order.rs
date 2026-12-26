//! Sorts the declarations that apply to an element by origin, context, layer and specificity.
use super::*;
use std::cmp::Ordering;

struct ScopedRule<'a> {
    rule: &'a Rule,
    context: u8,
    proximity: usize,
}

impl ScopedRule<'_> {
    fn normal_order(&self, other: &Self) -> Ordering {
        other
            .context
            .cmp(&self.context)
            .then_with(|| self.rule.layer_rank.cmp(&other.rule.layer_rank))
            .then_with(|| self.order_in_layer(other))
    }

    /// Importance reverses the order of contexts and layers.
    fn important_order(&self, other: &Self) -> Ordering {
        self.context
            .cmp(&other.context)
            .then_with(|| other.rule.layer_rank.cmp(&self.rule.layer_rank))
            .then_with(|| self.order_in_layer(other))
    }

    fn order_in_layer(&self, other: &Self) -> Ordering {
        let (left, right) = (self.rule, other.rule);
        left.selector
            .specificity
            .cmp(&right.selector.specificity)
            .then_with(|| other.proximity.cmp(&self.proximity))
            .then_with(|| left.order.cmp(&right.order))
    }
}

/// The shadow depth that rules of each scope sort at for one element.
struct Contexts {
    outer: u8,
    slot: u8,
}

impl Contexts {
    fn new(node: &NodeRef, matching: &[&Rule]) -> Self {
        let mut scopes = matching.iter().map(|rule| rule.scope);
        let scoped = scopes.any(|scope| !matches!(scope, RuleScope::Document));
        let outer = if scoped {
            shadow_context_depth(&Node::tree_root(node))
        } else {
            0
        };
        let mut scopes = matching.iter().map(|rule| rule.scope);
        let slotted = scopes.any(|scope| matches!(scope, RuleScope::Slotted(_)));
        let slot = slotted.then(|| Node::assigned_slot(node)).flatten();
        Self {
            outer,
            slot: slot.map_or(outer, |slot| shadow_context_depth(&Node::tree_root(&slot))),
        }
    }

    fn of(&self, node: &NodeRef, rule: &Rule) -> u8 {
        if rule.part.is_some() {
            return part_context_depth(node, rule.scope).unwrap_or(self.outer);
        }
        match rule.scope {
            RuleScope::Document => 0,
            RuleScope::Shadow(_) | RuleScope::HostChild(_) => self.outer,
            RuleScope::Host(_) => self.outer.saturating_add(1),
            RuleScope::Slotted(_) => self.slot,
        }
    }
}

impl StyleSet {
    pub(super) fn cascaded_declarations<'a>(
        &'a self,
        input: &AuthorCascadeInput<'a>,
    ) -> Vec<Cascaded<'a>> {
        let node = input.node;
        let contexts = Contexts::new(node, input.matching);
        let mut rules = input
            .matching
            .iter()
            .map(|rule| ScopedRule {
                rule,
                context: contexts.of(node, rule),
                proximity: scope::proximity(rule, node).unwrap_or(usize::MAX),
            })
            .collect::<Vec<_>>();
        rules.sort_by(ScopedRule::normal_order);
        let element = |declarations, important, band| {
            let layer = LayerKey {
                band,
                context: contexts.outer,
                rank: 0,
            };
            self.element_declarations(node, declarations, important, layer)
        };
        let mut cascaded = Vec::new();
        for rule in &rules {
            cascaded.extend(rule_declarations(rule, false, LayerKey::NORMAL_RULES));
        }
        let inline = input.inline_declarations;
        cascaded.extend(element(inline, false, LayerKey::NORMAL_INLINE));
        let animations = input.animation_declarations;
        cascaded.extend(element(animations, false, LayerKey::ANIMATIONS));

        if layers_or_contexts_differ(&rules) {
            rules.sort_by(ScopedRule::important_order);
        }
        let inline_at = rules.partition_point(|rule| rule.context <= contexts.outer);
        let (before, after) = rules.split_at(inline_at);
        for rule in before {
            cascaded.extend(rule_declarations(rule, true, LayerKey::IMPORTANT_RULES));
        }
        cascaded.extend(element(inline, true, LayerKey::IMPORTANT_INLINE));
        for rule in after {
            cascaded.extend(rule_declarations(rule, true, LayerKey::IMPORTANT_RULES));
        }
        let transitions = input.transition_declarations;
        cascaded.extend(element(transitions, false, LayerKey::TRANSITIONS));
        cascaded
    }

    fn element_declarations<'a>(
        &'a self,
        node: &'a NodeRef,
        declarations: &'a [Declaration],
        important: bool,
        layer: LayerKey,
    ) -> impl Iterator<Item = Cascaded<'a>> {
        declarations
            .iter()
            .filter(move |declaration| declaration.important == important)
            .map(move |declaration| Cascaded {
                declaration,
                name_scope: tree_scope(node),
                base_url: &self.document_base_url,
                layer,
            })
    }
}

fn rule_declarations<'a>(
    rule: &ScopedRule<'a>,
    important: bool,
    band: u8,
) -> impl Iterator<Item = Cascaded<'a>> {
    let ScopedRule { rule, context, .. } = *rule;
    rule.declarations
        .iter()
        .filter(move |declaration| declaration.important == important)
        .map(move |declaration| Cascaded {
            declaration,
            name_scope: rule_scope(rule.scope),
            base_url: &rule.base_url,
            layer: LayerKey {
                band,
                context,
                rank: rule.layer_rank,
            },
        })
}

fn layers_or_contexts_differ(rules: &[ScopedRule<'_>]) -> bool {
    let first = rules.first().map(|rule| rule.context);
    rules
        .iter()
        .any(|rule| rule.rule.layer_rank != u32::MAX || Some(rule.context) != first)
}
