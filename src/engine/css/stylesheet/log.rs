//! What parsing a stylesheet leaves behind besides its rules.
use super::*;
use std::ops::Range;

/// The layers and rules of a parse in source order, and where in the source its rules are.
#[derive(Default)]
pub(in crate::engine::css) struct ParseLog<'a> {
    pub(in crate::engine::css) events: Vec<LayerEvent>,
    pub(in crate::engine::css) blocks: RuleBlocks,
    earlier: Option<(&'a RuleBlocks, &'a [Rule])>,
    source_start: usize,
}

/// The style rules that parse to the same rules in every media environment: the offset of each
/// in the source, in order, with the rules it became.
#[derive(Debug, Default)]
pub(in crate::engine::css) struct RuleBlocks(Vec<(usize, Range<usize>)>);

impl RuleBlocks {
    fn at(&self, offset: usize) -> Option<Range<usize>> {
        let index = self.0.binary_search_by_key(&offset, |(start, _)| *start);
        index.ok().map(|index| self.0[index].1.clone())
    }
}

impl<'a> ParseLog<'a> {
    /// Continues from an earlier parse of the same source, for another media environment.
    pub(in crate::engine::css) fn after(earlier: Option<(&'a RuleBlocks, &'a [Rule])>) -> Self {
        Self {
            earlier,
            ..Self::default()
        }
    }

    pub(super) fn begin(&mut self, source: &str) {
        self.source_start = source.as_ptr() as usize;
    }

    pub(super) fn push(&mut self, event: LayerEvent) {
        self.events.push(event);
    }

    /// The offset of a rule in the source, if it can be parsed once for all environments.
    /// Rules in `@scope` are also left out, whose text may be a copy.
    pub(super) fn offset(&self, prelude: &str, body: &str, scoped: bool) -> Option<usize> {
        (!scoped && !body.contains('@')).then(|| prelude.as_ptr() as usize - self.source_start)
    }

    /// Repeats the rules that the earlier parse found at `offset`. They keep their identity, so
    /// styles that came from them stay valid.
    pub(super) fn repeat(
        &mut self,
        offset: usize,
        layer: &[LayerSegment],
        next_order: &mut u32,
        output: &mut Vec<Rule>,
        rule_limit: usize,
    ) -> bool {
        let Some((blocks, rules)) = self.earlier else {
            return false;
        };
        let Some(range) = blocks.at(offset) else {
            return false;
        };
        if output.len() + range.len() > rule_limit {
            return false;
        }
        let start = output.len();
        for rule in &rules[range] {
            self.events.push(LayerEvent::Rule(output.len()));
            output.push(Rule {
                data: Rc::clone(&rule.data),
                order: *next_order,
                // Anonymous layers are numbered by the ones before them.
                layer: (!layer.is_empty()).then(|| layer.to_vec()),
                layer_rank: u32::MAX,
            });
            *next_order = next_order.wrapping_add(1);
        }
        self.blocks.0.push((offset, start..output.len()));
        true
    }

    /// Remembers the rules parsed at `offset`, unless the rule limit cut them short.
    pub(super) fn parsed(&mut self, offset: usize, start: usize, end: usize, rule_limit: usize) {
        if end < rule_limit {
            self.blocks.0.push((offset, start..end));
        }
    }
}
