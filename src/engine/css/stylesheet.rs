//! Stylesheet rule and declaration parsing.

use super::layers::{
    LayerEvent, LayerPath, LayerSegment, layer_prelude, parse_layer_name, parse_layer_statement,
};
use super::media::MediaEnvironment;
use super::*;
use crate::limits::{
    MAX_CSS_DECLARATIONS_PER_RULE, MAX_CSS_NESTING_DEPTH, MAX_CSS_RULES_PER_STYLESHEET,
    MAX_CSS_SOURCE_BYTES, MAX_PAGE_CSS_RULES, bounded_utf8_prefix,
};
use std::rc::Rc;
mod comments;
mod declarations;
pub(crate) mod font_faces;
mod log;
pub(super) use comments::strip_comments;
pub(crate) mod keyframes;
mod nesting;
mod part_selectors;
mod scope;
mod shadow_selectors;
mod style_selectors;
pub(super) use declarations::parse_declarations;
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
        base_url,
        media_environment,
        next_order,
        output,
        scope,
        0,
        rule_limit,
        &[],
        &import_scopes,
        false,
        implicit_scope_root,
        &mut next_anonymous,
        log,
    );
}

#[allow(clippy::too_many_arguments)]
fn parse_rule_list(
    css: &str,
    base_url: &str,
    media_environment: MediaEnvironment,
    next_order: &mut u32,
    output: &mut Vec<Rule>,
    scope: RuleScope,
    nesting_depth: usize,
    rule_limit: usize,
    current_layer: &[LayerSegment],
    css_scopes: &[CssScope],
    relative_scope_selectors: bool,
    implicit_scope_root: Option<NodeId>,
    next_anonymous: &mut u64,
    log: &mut ParseLog<'_>,
) {
    if nesting_depth >= MAX_CSS_NESTING_DEPTH || output.len() >= rule_limit {
        return;
    }
    let mut cursor = 0;
    while cursor < css.len() && output.len() < rule_limit {
        cursor = skip_css_whitespace(css, cursor);
        if cursor >= css.len() {
            break;
        }
        if css.as_bytes()[cursor] == b'@'
            && let Some(semicolon) = find_css_delimiter(css, cursor, ';')
            && find_css_delimiter(css, cursor, '{').is_none_or(|open| semicolon < open)
        {
            // CSS Syntax allows statement at-rules such as @charset and @import to end with a
            // semicolon. They do not own the next qualified-rule block. Unknown statements are
            // ignored here; resource loading handles imports separately.
            let prelude = css[cursor..semicolon].trim();
            if let Some(paths) = parse_layer_statement(prelude) {
                for name in paths {
                    let mut path = current_layer.to_vec();
                    path.extend(name);
                    log.push(LayerEvent::Declare(path));
                }
            }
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
        let body = &css[open + 1..close];
        if at_rule_prelude(prelude, "media").is_some() {
            if media::media_matches_for_environment(prelude, media_environment) {
                parse_rule_list(
                    body,
                    base_url,
                    media_environment,
                    next_order,
                    output,
                    scope,
                    nesting_depth + 1,
                    rule_limit,
                    current_layer,
                    css_scopes,
                    relative_scope_selectors,
                    implicit_scope_root,
                    next_anonymous,
                    log,
                );
            }
        } else if at_rule_prelude(prelude, "supports").is_some() {
            if supports::supports_matches(prelude) {
                parse_rule_list(
                    body,
                    base_url,
                    media_environment,
                    next_order,
                    output,
                    scope,
                    nesting_depth + 1,
                    rule_limit,
                    current_layer,
                    css_scopes,
                    relative_scope_selectors,
                    implicit_scope_root,
                    next_anonymous,
                    log,
                );
            }
        } else if let Some(name) = layer_prelude(prelude) {
            let mut path = current_layer.to_vec();
            if name.is_empty() {
                path.push(LayerSegment::Anonymous(*next_anonymous));
                *next_anonymous = next_anonymous.saturating_add(1);
            } else if let Some(parsed) = parse_layer_name(name) {
                path.extend(parsed);
            } else {
                cursor = close + 1;
                continue;
            }
            log.push(LayerEvent::Declare(path.clone()));
            parse_rule_list(
                body,
                base_url,
                media_environment,
                next_order,
                output,
                scope,
                nesting_depth + 1,
                rule_limit,
                &path,
                css_scopes,
                relative_scope_selectors,
                implicit_scope_root,
                next_anonymous,
                log,
            );
        } else if let Some(boundaries) = at_rule_prelude(prelude, "scope") {
            if let Some(boundary) =
                scope::parse_scope_prelude(boundaries, !css_scopes.is_empty(), implicit_scope_root)
            {
                let mut nested = css_scopes.to_vec();
                nested.push(boundary);
                scope::parse_scope_contents(
                    body,
                    nesting_depth + 1,
                    current_layer,
                    &mut nesting::Context {
                        base_url,
                        environment: media_environment,
                        next_order,
                        output,
                        scope,
                        css_scopes: &nested,
                        relative_scope_selectors: true,
                        implicit_scope_root,
                        rule_limit,
                        next_anonymous,
                        log,
                    },
                );
            }
        } else if !prelude.starts_with('@') {
            let scoped = relative_scope_selectors || !css_scopes.is_empty();
            let offset = log.offset(prelude, body, scoped);
            if offset.is_some_and(|offset| {
                log.repeat(offset, current_layer, next_order, output, rule_limit)
            }) {
                cursor = close + 1;
                continue;
            }
            let start = output.len();
            nesting::parse_style_rule(
                prelude,
                body,
                nesting_depth,
                current_layer,
                None,
                &mut nesting::Context {
                    base_url,
                    environment: media_environment,
                    next_order,
                    output,
                    scope,
                    css_scopes,
                    relative_scope_selectors,
                    implicit_scope_root,
                    rule_limit,
                    next_anonymous,
                    log,
                },
            );
            if let Some(offset) = offset {
                log.parsed(offset, start, output.len(), rule_limit);
            }
        }
        cursor = close + 1;
    }
}

#[cfg(test)]
mod tests;
