//! Conditional groups and layer identities reuse the stylesheet's native syntax helpers.
use super::*;
use groups::{Group, declared_layers, layer_path};

pub(in crate::engine::css) struct Collection {
    pub(in crate::engine::css) definitions: Vec<KeyframeDefinition>,
    pub(in crate::engine::css) layers: Vec<LayerPath>,
}

pub(in crate::engine::css) fn collect_with_layers(
    css: &str,
    environment: MediaEnvironment,
    scope: RuleScope,
) -> Collection {
    let (css, _) = bounded_utf8_prefix(css, MAX_CSS_SOURCE_BYTES);
    let mut collector = Collector {
        environment,
        scope,
        next_anonymous: 1,
        result: Collection {
            definitions: Vec::new(),
            layers: Vec::new(),
        },
    };
    // Most sheets declare neither; skip tokenizing them a second time.
    if may_contain_at_rule(css, &["keyframes", "-webkit-keyframes", "layer"]) {
        collector.rules(&strip_comments(css), 0, &[], false);
    }
    collector.result
}

struct Collector {
    environment: MediaEnvironment,
    scope: RuleScope,
    next_anonymous: u64,
    result: Collection,
}

impl Collector {
    fn declare(&mut self, path: LayerPath) {
        if self.result.layers.len() < MAX_CSS_RULES_PER_STYLESHEET {
            self.result.layers.push(path);
        }
    }

    fn rules(&mut self, css: &str, depth: usize, layer: &[LayerSegment], in_style: bool) {
        if depth >= MAX_CSS_NESTING_DEPTH {
            return;
        }
        for item in nesting::block_items(css) {
            if self.result.definitions.len() == MAX_KEYFRAME_DEFINITIONS {
                break;
            }
            match item {
                nesting::BlockItem::Statement(prelude) => {
                    for path in declared_layers(layer, prelude) {
                        self.declare(path);
                    }
                }
                nesting::BlockItem::Declarations(_) => {}
                nesting::BlockItem::Rule { prelude, body, .. } => {
                    let keyframes = at_rule_prelude(prelude, "keyframes")
                        .or_else(|| at_rule_prelude(prelude, "-webkit-keyframes"));
                    match keyframes {
                        Some(name) if !in_style => self.define(name, body, layer),
                        Some(_) => {}
                        None => self.group(prelude, body, depth, layer, in_style),
                    }
                }
            }
        }
    }

    fn define(&mut self, prelude: &str, body: &str, layer: &[LayerSegment]) {
        if let Some(name) = name(prelude) {
            self.result.definitions.push(KeyframeDefinition {
                name,
                blocks: blocks(body),
                scope: self.scope,
                layer: layer.to_vec(),
                layer_rank: u32::MAX,
            });
        }
    }

    fn group(
        &mut self,
        prelude: &str,
        body: &str,
        depth: usize,
        layer: &[LayerSegment],
        in_style: bool,
    ) {
        let (enabled, in_style) = match Group::of(prelude, self.environment) {
            Group::Conditional(applies) => (applies, in_style),
            Group::Layer(name) => {
                if let Some(path) = layer_path(layer, name, &mut self.next_anonymous) {
                    self.declare(path.clone());
                    self.rules(body, depth + 1, &path, in_style);
                }
                return;
            }
            Group::Scope(boundaries) => {
                let scope = scope::parse_scope_prelude(boundaries, depth > 0, None);
                (scope.is_some(), in_style)
            }
            Group::Style => (true, true),
            Group::Other => (false, in_style),
        };
        if enabled {
            self.rules(body, depth + 1, layer, in_style);
        }
    }
}
