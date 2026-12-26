//! Expansion follows each import occurrence, not fetch completion order. Ancestor edges
//! terminate cycles; a diamond or repeated import still has independent cascade positions.
use super::*;
use crate::engine::css::StylesheetSource;
use crate::engine::css::layers::{LayerPath, LayerSegment};
use std::borrow::Cow;
use std::collections::HashMap;

pub(crate) struct Expansion<'a> {
    pub(crate) sheets: Vec<ExpandedSheet<'a>>,
    pub(crate) layer_declarations: Vec<(usize, LayerPath)>,
    pub(crate) urls: Vec<String>,
    pub(crate) truncated: bool,
}

pub(crate) struct ExpandedSheet<'a> {
    pub(crate) sheet: Cow<'a, StylesheetSource>,
    pub(crate) layer_prefix: LayerPath,
    /// Outer-to-inner import scopes for this particular occurrence.
    pub(crate) scope_prefixes: Vec<String>,
}

impl std::ops::Deref for ExpandedSheet<'_> {
    type Target = StylesheetSource;

    fn deref(&self) -> &Self::Target {
        &self.sheet
    }
}

pub(crate) fn expand<'a>(
    base_url: &str,
    imports: &[Import],
    sources: &'a [StylesheetSource],
    environment: MediaEnvironment,
) -> Expansion<'a> {
    expand_owned(base_url, imports, sources, environment, &[])
}

pub(crate) fn expand_owned<'a>(
    base_url: &str,
    imports: &[Import],
    sources: &'a [StylesheetSource],
    environment: MediaEnvironment,
    overrides: &[SheetOverride],
) -> Expansion<'a> {
    if imports.is_empty() {
        return Expansion {
            sheets: Vec::new(),
            layer_declarations: Vec::new(),
            urls: Vec::new(),
            truncated: false,
        };
    }
    let loaded = sources
        .iter()
        .filter_map(|s| s.owner_url.as_deref().map(|url| (url, s)))
        .collect();
    let mut graph = Graph {
        loaded,
        environment,
        path: vec![base_url.split('#').next().unwrap_or(base_url).to_string()],
        remaining: MAX_IMPORT_OCCURRENCES,
        overrides,
        occurrence: Vec::new(),
        result: Expansion {
            sheets: Vec::new(),
            layer_declarations: Vec::new(),
            urls: Vec::new(),
            truncated: false,
        },
        next_anonymous: 1,
    };
    graph.visit(base_url, imports, &[], &[]);
    graph.result
}

struct Graph<'a, 'b> {
    loaded: HashMap<&'a str, &'a StylesheetSource>,
    environment: MediaEnvironment,
    path: Vec<String>,
    remaining: usize,
    overrides: &'b [SheetOverride],
    occurrence: Vec<usize>,
    result: Expansion<'a>,
    next_anonymous: u64,
}

impl Graph<'_, '_> {
    fn visit(
        &mut self,
        base: &str,
        imports: &[Import],
        parent_layer: &[LayerSegment],
        parent_scopes: &[String],
    ) {
        for (index, import) in imports.iter().enumerate() {
            self.occurrence.push(index);
            let within_limits = self.visit_import(base, import, parent_layer, parent_scopes);
            self.occurrence.pop();
            if !within_limits {
                self.result.truncated = true;
                return;
            }
        }
    }

    /// Returns false when the occurrence limits stop the expansion of this sheet.
    fn visit_import(
        &mut self,
        base: &str,
        import: &Import,
        parent_layer: &[LayerSegment],
        parent_scopes: &[String],
    ) -> bool {
        // A statement before this import participates in layer order even when
        // the import's media/supports condition is false or its fetch fails.
        for declared in &import.preceding_layers {
            let mut path = parent_layer.to_vec();
            path.extend(declared.iter().cloned());
            self.declare_layer(path);
        }
        let overridden = self.overrides.iter().find(|s| s.path == self.occurrence);
        let mut effective = import.clone();
        if let Some(sheet) = overridden {
            effective.media.clone_from(&sheet.media);
        }
        if !effective.matches(self.environment) || overridden.is_some_and(|s| s.disabled) {
            return true;
        }
        let layer_prefix = self.layer_prefix(import, parent_layer);
        if self.remaining == 0 || self.path.len() >= crate::limits::MAX_CSS_NESTING_DEPTH {
            return false;
        }
        self.remaining -= 1;
        if let Some(url) = resolve(base, &import.href) {
            let mut scope_prefixes = parent_scopes.to_vec();
            scope_prefixes.extend(import.scope.clone());
            self.visit_sheet(url, overridden, layer_prefix, scope_prefixes);
        }
        true
    }

    fn declare_layer(&mut self, path: LayerPath) {
        let position = self.result.sheets.len();
        self.result.layer_declarations.push((position, path));
    }

    fn layer_prefix(&mut self, import: &Import, parent: &[LayerSegment]) -> LayerPath {
        let mut prefix = parent.to_vec();
        if let Some(name) = import.layer.as_deref() {
            if name.is_empty() {
                prefix.push(LayerSegment::ImportAnonymous(self.next_anonymous));
                self.next_anonymous = self.next_anonymous.saturating_add(1);
            } else if let Some(parsed) = crate::engine::css::layers::parse_layer_name(name) {
                prefix.extend(parsed);
            }
            self.declare_layer(prefix.clone());
        }
        prefix
    }

    fn visit_sheet(
        &mut self,
        url: String,
        overridden: Option<&SheetOverride>,
        layer_prefix: LayerPath,
        scope_prefixes: Vec<String>,
    ) {
        let sheet = self.loaded.get(url.as_str()).copied();
        if self.path.contains(&url)
            || sheet.is_some_and(|sheet| self.path.contains(&sheet.base_url))
        {
            return;
        }
        self.result.urls.push(url.clone());
        let Some(sheet) = sheet else {
            return;
        };
        let sheet = if let Some(overridden) = overridden {
            let mut copy = sheet.clone();
            copy.source.clone_from(&overridden.source);
            copy.imports = parse(&copy.source);
            Cow::Owned(copy)
        } else {
            Cow::Borrowed(sheet)
        };
        self.path.push(url);
        self.path.push(sheet.base_url.clone());
        self.visit(
            &sheet.base_url,
            &sheet.imports,
            &layer_prefix,
            &scope_prefixes,
        );
        self.path.pop();
        self.path.pop();
        self.result.sheets.push(ExpandedSheet {
            sheet,
            layer_prefix,
            scope_prefixes,
        });
    }
}
