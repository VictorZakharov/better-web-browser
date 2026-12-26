//! Stylesheet rule and declaration parsing.

use super::layers::{
    LayerEvent, LayerPath, LayerSegment, layer_prelude, parse_layer_name, parse_layer_statement,
};
use super::media::MediaEnvironment;
use super::syntax::{Unquoted, closing_bracket};
use super::*;
use crate::limits::{
    MAX_CSS_DECLARATIONS_PER_RULE, MAX_CSS_NESTING_DEPTH, MAX_CSS_RULES_PER_STYLESHEET,
    MAX_CSS_SOURCE_BYTES, MAX_PAGE_CSS_RULES, bounded_utf8_prefix,
};
use std::rc::Rc;
mod comments;
mod declarations;
pub(crate) mod font_faces;
mod groups;
mod log;
pub(super) use comments::strip_comments;
pub(crate) mod keyframes;
mod nesting;
mod part_selectors;
mod scope;
mod shadow_selectors;
mod style_selectors;
pub(super) use declarations::parse_declarations;
use groups::Group;
pub(super) use log::{ParseLog, RuleBlocks};
pub(super) use scope::CssScope;
pub(crate) use scope::import_scope_prelude;
pub(crate) use scope::scope_boundary_text;
use shadow_selectors::scoped_selector;

#[derive(Clone, Debug)]
pub(super) struct PartSelector {
    pub(super) origin: Selector,
    pub(super) names: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct Rule {
    // The same parsed payload can occur at different positions in independent cascades.
    data: Rc<RuleData>,
    pub(super) order: u32,
    pub(super) layer: Option<LayerPath>,
    pub(super) layer_rank: u32,
}

#[derive(Debug)]
pub(super) struct RuleData {
    pub(super) selector: Selector,
    pub(super) pseudo: Option<PseudoElement>,
    pub(super) host_condition: Option<Selector>,
    pub(super) host_context: bool,
    pub(super) slotted_origin: Option<Selector>,
    pub(super) slotted_host_child: bool,
    pub(super) part: Option<PartSelector>,
    pub(super) declarations: Vec<Declaration>,
    pub(super) base_url: String,
    pub(super) scope: RuleScope,
    pub(super) css_scopes: Vec<CssScope>,
}

impl Rule {
    /// Identifies a parsed rule payload shared between compiled cascades.
    pub(super) fn data_ptr(&self) -> *const RuleData {
        Rc::as_ptr(&self.data)
    }

    pub(super) fn payload(&self) -> Rc<RuleData> {
        Rc::clone(&self.data)
    }
}

impl std::ops::Deref for Rule {
    type Target = RuleData;

    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum RuleScope {
    Document,
    Shadow(NodeId),
    Host(NodeId),
    HostChild(NodeId),
    Slotted(NodeId),
}

#[derive(Debug, Clone)]
pub(super) struct Declaration {
    pub(super) name: String,
    pub(super) value: String,
    pub(super) important: bool,
    pub(super) possible_revert_layer: bool,
    /// The value may resolve to `revert` or `revert-layer`, directly, escaped, or through a
    /// `var()` fallback. Elements none of whose declarations can revert skip the revert origin.
    pub(super) possible_revert: bool,
    pub(super) may_use_var: bool,
    // Parsed declarations are immutable; shared rule payloads reuse this token preparation.
    pub(super) literal_value: std::cell::OnceCell<Option<String>>,
    pub(super) substitution: super::variables::SubstitutionMemo,
}

#[cfg(test)]
pub(super) fn parse_stylesheet(
    css: &str,
    base_url: &str,
    media_environment: MediaEnvironment,
    next_order: &mut u32,
    output: &mut Vec<Rule>,
    scope: RuleScope,
) {
    parse_stylesheet_with_rule_budget(
        css,
        base_url,
        media_environment,
        next_order,
        output,
        scope,
        MAX_PAGE_CSS_RULES,
    );
}

/// Parse only the prefix that can participate in the requesting cascade. The normal source,
/// nesting, per-sheet, declaration and total-page limits remain in force.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(super) fn parse_stylesheet_with_rule_budget(
    css: &str,
    base_url: &str,
    media_environment: MediaEnvironment,
    next_order: &mut u32,
    output: &mut Vec<Rule>,
    scope: RuleScope,
    rule_budget: usize,
) {
    let mut log = ParseLog::default();
    parse_stylesheet_with_layer_events(
        css,
        base_url,
        media_environment,
        next_order,
        output,
        scope,
        rule_budget,
        None,
        &[],
        &mut log,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_stylesheet_with_layer_events(
    css: &str,
    base_url: &str,
    media_environment: MediaEnvironment,
    next_order: &mut u32,
    output: &mut Vec<Rule>,
    scope: RuleScope,
    rule_budget: usize,
    implicit_scope_root: Option<NodeId>,
    import_scope_prefixes: &[String],
    log: &mut ParseLog<'_>,
) {
    if output.len() >= MAX_PAGE_CSS_RULES || rule_budget == 0 {
        return;
    }
    let (css, _) = bounded_utf8_prefix(css, MAX_CSS_SOURCE_BYTES);
    let css = strip_comments(css);
    log.begin(&css);
    let rule_limit = output
        .len()
        .saturating_add(MAX_CSS_RULES_PER_STYLESHEET.min(rule_budget))
        .min(MAX_PAGE_CSS_RULES);
    let mut next_anonymous = 1;
    let mut import_scopes = Vec::with_capacity(import_scope_prefixes.len());
    for contents in import_scope_prefixes {
        let Some(prelude) = scope::import_scope_prelude(contents) else {
            return;
        };
        let Some(boundary) =
            scope::parse_scope_prelude(&prelude, !import_scopes.is_empty(), implicit_scope_root)
        else {
            return;
        };
        import_scopes.push(boundary);
    }
    parse_rule_list(
        &css,
        0,
        &[],
        &mut nesting::Context {
            base_url,
            environment: media_environment,
            next_order,
            output,
            scope,
            css_scopes: &import_scopes,
            relative_scope_selectors: false,
            implicit_scope_root,
            rule_limit,
            next_anonymous: &mut next_anonymous,
            log,
        },
    );
}

fn parse_rule_list(
    css: &str,
    depth: usize,
    layer: &[LayerSegment],
    context: &mut nesting::Context<'_, '_>,
) {
    if depth >= MAX_CSS_NESTING_DEPTH {
        return;
    }
    let mut cursor = 0;
    while cursor < css.len() && !context.is_full() {
        cursor = skip_css_whitespace(css, cursor);
        if cursor >= css.len() {
            break;
        }
        if let Some(semicolon) = statement_end(css, cursor) {
            context.declare_layers(css[cursor..semicolon].trim(), layer);
            cursor = semicolon + 1;
            continue;
        }
        let Some(open) = find_css_delimiter(css, cursor, '{') else {
            break;
        };
        let prelude = crate::engine::css::selector_parser::trim_selector(&css[cursor..open]);
        let Some(close) = find_matching_brace(css, open) else {
            break;
        };
        parse_block(prelude, &css[open + 1..close], depth, layer, context);
        cursor = close + 1;
    }
}

/// The semicolon that ends a statement at-rule at `start`.
///
/// CSS Syntax allows statement at-rules such as @charset and @import to end with a
/// semicolon. They do not own the next qualified-rule block. Unknown statements are
/// ignored; resource loading handles imports separately.
fn statement_end(css: &str, start: usize) -> Option<usize> {
    if css.as_bytes()[start] != b'@' {
        return None;
    }
    let semicolon = find_css_delimiter(css, start, ';')?;
    find_css_delimiter(css, start, '{')
        .is_none_or(|open| semicolon < open)
        .then_some(semicolon)
}

fn parse_block(
    prelude: &str,
    body: &str,
    depth: usize,
    layer: &[LayerSegment],
    context: &mut nesting::Context<'_, '_>,
) {
    match Group::of(prelude, context.environment) {
        Group::Conditional(true) => parse_rule_list(body, depth + 1, layer, context),
        Group::Conditional(false) | Group::Other => {}
        Group::Layer(name) => {
            if let Some(path) = context.enter_layer(layer, name) {
                parse_rule_list(body, depth + 1, &path, context);
            }
        }
        Group::Scope(boundaries) => {
            let is_nested = !context.css_scopes.is_empty();
            let root = context.implicit_scope_root;
            if let Some(boundary) = scope::parse_scope_prelude(boundaries, is_nested, root) {
                context.parse_scoped(boundary, body, depth + 1, layer);
            }
        }
        Group::Style => parse_top_level_style(prelude, body, depth, layer, context),
    }
}

fn parse_top_level_style(
    prelude: &str,
    body: &str,
    depth: usize,
    layer: &[LayerSegment],
    context: &mut nesting::Context<'_, '_>,
) {
    let limit = context.rule_limit;
    let scoped = context.relative_scope_selectors || !context.css_scopes.is_empty();
    let offset = context.log.offset(prelude, body, scoped);
    if offset.is_some_and(|offset| {
        context
            .log
            .repeat(offset, layer, context.next_order, context.output, limit)
    }) {
        return;
    }
    let start = context.output.len();
    nesting::parse_style_rule(prelude, body, depth, layer, None, context);
    if let Some(offset) = offset {
        let end = context.output.len();
        context.log.parsed(offset, start, end, limit);
    }
}

#[cfg(test)]
mod tests;
