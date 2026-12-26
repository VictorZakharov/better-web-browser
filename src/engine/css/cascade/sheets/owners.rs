//! CSSOM's document/shadow-root style-sheet list follows owner tree order,
//! independently of response completion. Disconnected or disabled owners contribute no rules.
//! https://drafts.csswg.org/cssom/#document-css-style-sheets
use super::*;
use crate::engine::css::imports::{self, Import};
#[cfg(test)]
mod tests;

pub(super) fn append(
    root: &NodeRef,
    base_url: &str,
    resources: &[StylesheetSource],
    environment: MediaEnvironment,
    inputs: &mut Vec<SheetInput>,
    scope: RuleScope,
) {
    let loaded: HashMap<_, _> = resources
        .iter()
        .filter_map(|source| source.owner_url.as_deref().map(|url| (url, source)))
        .collect();
    for node in Node::descendants(root) {
        if !matches!(node.tag_name(), Some("style" | "link"))
            || Node::sheet_disabled(&node)
            || !is_css(&node)
        {
            continue;
        }
        let overrides = node.sheet_overrides();
        let own = overrides.iter().find(|sheet| sheet.path.is_empty());
        let media = own.map(|sheet| sheet.media.clone());
        if !media_applies(media.or_else(|| node.attr("media")), environment) {
            continue;
        }
        let Some(mut content) = OwnedContent::of(&node, base_url, &loaded) else {
            continue;
        };
        if let Some(own) = own {
            content.replace_text(own.source.clone());
        }
        let implicit_scope_root = node
            .parent()
            .filter(|parent| parent.element().is_some())
            .map(|parent| parent.id())
            .or_else(|| default_scope_root(root));
        let expansion = crate::engine::css::imports::expand_owned(
            &content.base_url,
            &content.imports,
            resources,
            environment,
            &overrides,
        );
        let sheet = SheetInput::new(content.source, content.base_url, scope, implicit_scope_root);
        append_with_imports(inputs, expansion, sheet);
    }
}

fn is_css(owner: &NodeRef) -> bool {
    owner
        .attr("type")
        .is_none_or(|kind| kind.is_empty() || kind.eq_ignore_ascii_case("text/css"))
}

fn media_applies(query: Option<String>, environment: MediaEnvironment) -> bool {
    query.is_none_or(|query| {
        query.trim().is_empty() || media::media_matches_for_environment(&query, environment)
    })
}

/// The text of a `style` element's sheet, or of the sheet a `link` element loaded.
struct OwnedContent {
    source: String,
    base_url: String,
    imports: Vec<Import>,
}

impl OwnedContent {
    fn of(
        node: &NodeRef,
        base_url: &str,
        loaded: &HashMap<&str, &StylesheetSource>,
    ) -> Option<Self> {
        if node.tag_name() == Some("style") {
            let mut content = Self {
                source: String::new(),
                base_url: base_url.to_string(),
                imports: Vec::new(),
            };
            content.replace_text(node.text_content());
            return Some(content);
        }
        let rel = node.attr("rel")?;
        rel.split_ascii_whitespace()
            .find(|rel| rel.eq_ignore_ascii_case("stylesheet"))?;
        let href = node.attr("href").filter(|href| !href.trim().is_empty())?;
        let resource = loaded.get(imports::resolve(base_url, &href)?.as_str())?;
        Some(Self {
            source: resource.source.clone(),
            base_url: resource.base_url.clone(),
            imports: resource.imports.clone(),
        })
    }

    fn replace_text(&mut self, source: String) {
        self.imports = imports::parse(&source);
        self.source = source;
    }
}
