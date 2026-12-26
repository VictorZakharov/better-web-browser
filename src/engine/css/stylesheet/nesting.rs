//! CSS Nesting Level 1: ordered declarations and nested style/group rules.
use super::groups::{Group, declared_layers, layer_path};
use super::style_selectors::{StyleSelector, parse_style_selectors};
use super::*;

pub(super) struct Context<'a, 'log> {
    pub(super) base_url: &'a str,
    pub(super) environment: MediaEnvironment,
    pub(super) next_order: &'a mut u32,
    pub(super) output: &'a mut Vec<Rule>,
    pub(super) scope: RuleScope,
    pub(super) css_scopes: &'a [CssScope],
    pub(super) relative_scope_selectors: bool,
    pub(super) implicit_scope_root: Option<NodeId>,
    pub(super) rule_limit: usize,
    pub(super) next_anonymous: &'a mut u64,
    pub(super) log: &'a mut ParseLog<'log>,
}

impl<'log> Context<'_, 'log> {
    pub(super) fn is_full(&self) -> bool {
        self.output.len() >= self.rule_limit
    }

    /// Records the names of a `@layer` statement; other statements declare nothing.
    pub(super) fn declare_layers(&mut self, statement: &str, parent: &[LayerSegment]) {
        for path in declared_layers(parent, statement) {
            self.log.push(LayerEvent::Declare(path));
        }
    }

    /// Declares the layer of a `@layer` block, or returns `None` for an invalid name.
    pub(super) fn enter_layer(&mut self, parent: &[LayerSegment], name: &str) -> Option<LayerPath> {
        let path = layer_path(parent, name, self.next_anonymous)?;
        self.log.push(LayerEvent::Declare(path.clone()));
        Some(path)
    }

    /// Parses the contents of a `@scope` block inside the current scopes.
    pub(super) fn parse_scoped(
        &mut self,
        boundary: CssScope,
        body: &str,
        depth: usize,
        layer: &[LayerSegment],
    ) {
        let mut css_scopes = self.css_scopes.to_vec();
        css_scopes.push(boundary);
        let mut context = Context::<'_, 'log> {
            base_url: self.base_url,
            environment: self.environment,
            next_order: &mut *self.next_order,
            output: &mut *self.output,
            scope: self.scope,
            css_scopes: &css_scopes,
            relative_scope_selectors: true,
            implicit_scope_root: self.implicit_scope_root,
            rule_limit: self.rule_limit,
            next_anonymous: &mut *self.next_anonymous,
            log: &mut *self.log,
        };
        scope::parse_scope_contents(body, depth, layer, &mut context);
    }
}

#[derive(Clone, Copy)]
pub(super) enum BlockItem<'a> {
    Declarations(&'a str),
    Rule {
        prelude: &'a str,
        body: &'a str,
        source: &'a str,
    },
    Statement(&'a str),
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_style_rule(
    prelude: &str,
    body: &str,
    depth: usize,
    layer: &[LayerSegment],
    parent: Option<&[StyleSelector]>,
    context: &mut Context<'_, '_>,
) {
    if depth >= MAX_CSS_NESTING_DEPTH || context.output.len() >= context.rule_limit {
        return;
    }
    let Some(selectors) = parse_style_selectors(
        prelude,
        parent,
        context.scope,
        context.relative_scope_selectors,
    ) else {
        return;
    };
    parse_style_contents(body, depth, layer, &selectors, true, context);
}

fn parse_style_contents(
    body: &str,
    depth: usize,
    layer: &[LayerSegment],
    selectors: &[StyleSelector],
    emit_empty_initial: bool,
    context: &mut Context<'_, '_>,
) {
    if depth >= MAX_CSS_NESTING_DEPTH {
        return;
    }
    // Most author rules contain only declarations. Keep that path at one parse pass.
    if !body.as_bytes().contains(&b'{') && !body.as_bytes().contains(&b'@') {
        emit_declarations(body, emit_empty_initial, selectors, layer, context);
        return;
    }
    let mut first = emit_empty_initial;
    for item in block_items(body) {
        if context.is_full() {
            break;
        }
        let is_first = std::mem::take(&mut first);
        if let BlockItem::Declarations(text) = item {
            emit_declarations(text, is_first, selectors, layer, context);
            continue;
        }
        if is_first {
            emit_rules(selectors, Vec::new(), layer, context);
        }
        match item {
            BlockItem::Statement(text) => context.declare_layers(text, layer),
            BlockItem::Rule { prelude, body, .. } => {
                parse_nested_block(prelude, body, depth + 1, layer, selectors, context);
            }
            BlockItem::Declarations(_) => {}
        }
    }
    if first && !context.is_full() {
        emit_rules(selectors, Vec::new(), layer, context);
    }
}

fn emit_declarations(
    text: &str,
    emit_empty: bool,
    selectors: &[StyleSelector],
    layer: &[LayerSegment],
    context: &mut Context<'_, '_>,
) {
    let declarations = parse_declarations(text);
    if !declarations.is_empty() || emit_empty {
        emit_rules(selectors, declarations, layer, context);
    }
}

fn parse_nested_block(
    prelude: &str,
    body: &str,
    depth: usize,
    layer: &[LayerSegment],
    selectors: &[StyleSelector],
    context: &mut Context<'_, '_>,
) {
    match Group::of(prelude, context.environment) {
        Group::Conditional(true) => {
            parse_style_contents(body, depth, layer, selectors, false, context);
        }
        Group::Conditional(false) | Group::Other => {}
        Group::Layer(name) => {
            if let Some(path) = context.enter_layer(layer, name) {
                parse_style_contents(body, depth, &path, selectors, false, context);
            }
        }
        Group::Scope(boundaries) => {
            let parents = selectors
                .iter()
                .filter(|selector| selector.pseudo.is_none())
                .map(|selector| selector.selector.clone())
                .collect::<Vec<_>>();
            let root = context.implicit_scope_root;
            if let Some(boundary) = scope::parse_scope_prelude_in_style(boundaries, &parents, root)
            {
                context.parse_scoped(boundary, body, depth, layer);
            }
        }
        Group::Style => parse_style_rule(prelude, body, depth, layer, Some(selectors), context),
    }
}

fn emit_rules(
    selectors: &[StyleSelector],
    declarations: Vec<Declaration>,
    layer: &[LayerSegment],
    context: &mut Context<'_, '_>,
) {
    for parsed in selectors {
        if context.output.len() >= context.rule_limit {
            break;
        }
        context.output.push(Rule {
            order: *context.next_order,
            layer: (!layer.is_empty()).then(|| layer.to_vec()),
            layer_rank: u32::MAX,
            data: Rc::new(RuleData {
                selector: parsed.selector.clone(),
                pseudo: parsed.pseudo,
                host_condition: parsed.host_condition.clone(),
                host_context: parsed.host_context,
                slotted_origin: parsed.slotted_origin.clone(),
                slotted_host_child: parsed.slotted_host_child,
                part: parsed.part.clone(),
                declarations: declarations.clone(),
                base_url: context.base_url.to_string(),
                scope: parsed.scope,
                css_scopes: context.css_scopes.to_vec(),
            }),
        });
        context.log.push(LayerEvent::Rule(context.output.len() - 1));
        *context.next_order = context.next_order.wrapping_add(1);
    }
}

/// CSS Cascade 6 wraps each contiguous @scope declaration run in a zero-specificity rule.
pub(super) fn emit_scoped_declarations(
    text: &str,
    layer: &[LayerSegment],
    context: &mut Context<'_, '_>,
) {
    let declarations = parse_declarations(text);
    if declarations.is_empty() {
        return;
    }
    let selector = parse_selector(":where(:scope)").expect("fixed scoped declaration selector");
    emit_rules(
        &[StyleSelector::new(selector, None, context.scope)],
        declarations,
        layer,
        context,
    );
}

pub(super) fn block_items(input: &str) -> Vec<BlockItem<'_>> {
    let mut items = Items {
        input,
        items: Vec::new(),
        declarations_start: 0,
        item_start: 0,
    };
    let mut cursor = 0;
    let mut state = Boundaries::default();
    while cursor < input.len() {
        let character = input[cursor..].chars().next().unwrap();
        if state.is_boundary(character) {
            if character == '{' {
                let Some(close) = find_matching_brace(input, cursor) else {
                    break;
                };
                items.block(cursor, close);
                cursor = close + 1;
                continue;
            }
            items.semicolon(cursor);
        }
        cursor += character.len_utf8();
    }
    items.finish()
}

/// Finds the `;` and `{` outside strings, parentheses and brackets. Unlike the scans in
/// `syntax`, an escape outside a string has no effect here.
#[derive(Default)]
struct Boundaries {
    quote: Option<char>,
    escaped: bool,
    parentheses: u32,
    brackets: u32,
}

impl Boundaries {
    fn is_boundary(&mut self, character: char) -> bool {
        if let Some(active) = self.quote {
            if self.escaped {
                self.escaped = false;
            } else if character == '\\' {
                self.escaped = true;
            } else if character == active {
                self.quote = None;
            }
            return false;
        }
        match character {
            '\'' | '"' => self.quote = Some(character),
            '(' => self.parentheses += 1,
            ')' => self.parentheses = self.parentheses.saturating_sub(1),
            '[' => self.brackets += 1,
            ']' => self.brackets = self.brackets.saturating_sub(1),
            ';' | '{' => return self.parentheses == 0 && self.brackets == 0,
            _ => {}
        }
        false
    }
}

/// The items found so far. The text from `declarations_start` has no item yet; its last
/// part, from `item_start`, can still become a statement or the prelude of a rule.
struct Items<'a> {
    input: &'a str,
    items: Vec<BlockItem<'a>>,
    declarations_start: usize,
    item_start: usize,
}

impl<'a> Items<'a> {
    fn semicolon(&mut self, position: usize) {
        let statement = self.input[self.item_start..position].trim();
        if statement.starts_with('@') {
            self.declarations(self.item_start);
            self.items.push(BlockItem::Statement(statement));
            self.declarations_start = position + 1;
        }
        self.item_start = position + 1;
    }

    fn block(&mut self, open: usize, close: usize) {
        let prelude = self.input[self.item_start..open].trim();
        // A custom property may contain balanced braces as part of its value.
        if prelude.starts_with("--") && split_css_once(prelude, ':').is_some() {
            return;
        }
        self.declarations(self.item_start);
        self.items.push(BlockItem::Rule {
            prelude,
            body: &self.input[open + 1..close],
            source: &self.input[self.item_start..close + 1],
        });
        self.item_start = close + 1;
        self.declarations_start = close + 1;
    }

    fn declarations(&mut self, end: usize) {
        if self.declarations_start < end {
            let text = &self.input[self.declarations_start..end];
            self.items.push(BlockItem::Declarations(text));
        }
    }

    fn finish(mut self) -> Vec<BlockItem<'a>> {
        self.declarations(self.input.len());
        self.items
    }
}
