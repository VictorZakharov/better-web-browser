use super::{MAX_IMAGES, PageResource, PageScript};
use crate::engine::css::media::{MediaEnvironment, media_matches_for_environment};
use crate::engine::dom::{Dom, Node, NodeRef};
use crate::engine::script;
use crate::limits::{MAX_PAGE_SCRIPTS as MAX_SCRIPTS, MAX_STYLESHEETS};
use crate::navigation::{resolve_resource_url, resolve_url};
use std::collections::HashSet;

pub(super) fn document_base_url(dom: &Dom, source_url: &str) -> String {
    Node::first_base_href(&dom.document)
        .and_then(|href| resolve_url(source_url, &href))
        .unwrap_or_else(|| source_url.to_string())
}

pub(super) fn discover_resources(
    dom: &Dom,
    document_url: &str,
    base_url: &str,
    environment: MediaEnvironment,
) -> (Vec<PageResource>, Vec<PageScript>) {
    let mut resources = discover_non_script_resources(dom, document_url, base_url, environment);
    let mut scripts = Vec::new();
    let mut seen_script_resources = HashSet::new();
    for node in Node::shadow_including_descendants(&dom.document) {
        if node.tag_name() != Some("script") || scripts.len() >= MAX_SCRIPTS {
            continue;
        }
        if let Some(script) = prepare_script(node, base_url, scripts.len() + 1) {
            if script.node.attr("src").is_some() {
                let resource = PageResource::Script {
                    url: script.source_url.clone(),
                    kind: script.kind,
                    fetch_options: script.fetch_options,
                    script_source: crate::fetch::csp::ScriptSource {
                        nonce: script.node.attr("nonce"),
                        parser_inserted: script
                            .node
                            .element()
                            .is_some_and(|element| element.script_parser_inserted.get()),
                    },
                };
                if seen_script_resources.insert(resource.clone()) {
                    resources.push(resource);
                }
            }
            scripts.push(script);
        }
    }
    (resources, scripts)
}

pub(super) fn discover_non_script_resources(
    dom: &Dom,
    document_url: &str,
    base_url: &str,
    environment: MediaEnvironment,
) -> Vec<PageResource> {
    let mut resources = discover_link_and_image_resources(dom, document_url, base_url, environment);
    resources.extend(super::media_sources::discover(dom, base_url, environment));
    resources
}

/// Stylesheets, link hints, preloads and images; media selection is tracked separately.
pub(super) fn discover_link_and_image_resources(
    dom: &Dom,
    document_url: &str,
    base_url: &str,
    environment: MediaEnvironment,
) -> Vec<PageResource> {
    let mut discovery = LinkAndImageDiscovery::new(document_url, base_url, environment);
    for node in Node::shadow_including_descendants(&dom.document) {
        discovery.include(&node, || resolve_image_url(&node, base_url, environment));
    }
    discovery.finish()
}

/// The resources of links and images read in shadow-including tree order. One pass finds both;
/// images still follow every link-derived resource.
pub(super) struct LinkAndImageDiscovery<'a> {
    document_url: &'a str,
    base_url: &'a str,
    environment: MediaEnvironment,
    resources: Vec<PageResource>,
    images: Vec<PageResource>,
    seen_stylesheets: HashSet<String>,
    seen_images: HashSet<String>,
    preload_count: usize,
    origin_hint_count: usize,
    prefetch_count: usize,
    links_done: bool,
}

impl<'a> LinkAndImageDiscovery<'a> {
    pub(super) fn new(
        document_url: &'a str,
        base_url: &'a str,
        environment: MediaEnvironment,
    ) -> Self {
        Self {
            document_url,
            base_url,
            environment,
            resources: Vec::new(),
            images: Vec::new(),
            seen_stylesheets: HashSet::new(),
            seen_images: HashSet::new(),
            preload_count: 0,
            origin_hint_count: 0,
            prefetch_count: 0,
            links_done: false,
        }
    }

    /// Reads the next element. `image_url` resolves an image element's URL; it runs only for
    /// image elements read while fewer images than the page limit were found.
    pub(super) fn include(&mut self, node: &NodeRef, image_url: impl FnOnce() -> Option<String>) {
        let tag = node.tag_name();
        if tag == Some("link") {
            if !self.links_done {
                self.include_link(node);
            }
        } else if (matches!(tag, Some("img" | "image"))
            || (tag == Some("input")
                && node
                    .attr("type")
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("image"))))
            && self.seen_images.len() < MAX_IMAGES
            && let Some(url) = image_url()
            && self.seen_images.insert(url.clone())
        {
            self.images.push(PageResource::Image { url });
        }
    }

    fn include_link(&mut self, link: &NodeRef) {
        let rel = link.attr("rel").unwrap_or_default();
        let has_token = |name: &str| {
            rel.split_ascii_whitespace()
                .any(|token| token.eq_ignore_ascii_case(name))
        };
        self.include_hints(link);
        if self.preload_count < 32
            && (has_token("preload") || has_token("modulepreload"))
            && let Some(preload) =
                super::link_preloads::discover_link_preload(link, self.base_url, self.environment)
            && !self.resources.contains(&preload)
        {
            self.resources.push(preload);
            self.preload_count += 1;
        }
        if has_token("stylesheet") {
            self.include_stylesheet(link);
        }
    }

    fn include_hints(&mut self, link: &NodeRef) {
        for hint in
            super::resource_hints::discover_link_hints(link, self.document_url, self.base_url)
        {
            // OS DNS resolution can block a background worker until the platform times out.
            // Keep no more than two origins eligible per document.
            if self.resources.contains(&hint) {
                continue;
            }
            match hint {
                PageResource::OriginHint { .. } if self.origin_hint_count < 2 => {
                    self.resources.push(hint);
                    self.origin_hint_count += 1;
                }
                PageResource::Prefetch { .. } if self.prefetch_count < 2 => {
                    self.resources.push(hint);
                    self.prefetch_count += 1;
                }
                _ => {}
            }
        }
    }

    fn include_stylesheet(&mut self, link: &NodeRef) {
        if self.seen_stylesheets.len() >= MAX_STYLESHEETS {
            self.links_done = true;
            return;
        }
        if let Some(url) = link
            .attr("href")
            .filter(|href| !href.trim().is_empty())
            .and_then(|href| crate::engine::css::imports::resolve(self.base_url, &href))
            && self.seen_stylesheets.insert(url.clone())
        {
            self.resources.push(PageResource::Stylesheet { url });
        }
    }

    pub(super) fn finish(mut self) -> Vec<PageResource> {
        self.resources.extend(self.images);
        self.resources
    }
}

pub(crate) fn prepare_script(node: NodeRef, base_url: &str, ordinal: usize) -> Option<PageScript> {
    if node.namespace_uri() != Some("http://www.w3.org/1999/xhtml") {
        return None;
    }
    let kind = script_kind(&node)?;
    let fetch_options = script::ScriptFetchOptions::for_element(
        kind,
        node.attr("crossorigin").as_deref(),
        node.attr("referrerpolicy").as_deref(),
    );
    let external = node.attr("src");
    let is_external = external.is_some();
    let (source_url, code) = if let Some(source) = external {
        (
            resolve_resource_url(base_url, &source).unwrap_or_default(),
            None,
        )
    } else {
        let code = node.text_content();
        // An empty parser-inserted script is not prepared. Later child-text mutation
        // may prepare it; whitespace and comments, unlike an empty source, do run.
        // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
        if code.is_empty() {
            return None;
        }
        (format!("{base_url}#inline-script-{ordinal}"), Some(code))
    };
    let executes_after_parsing = node.attr("async").is_none()
        && (kind == script::ScriptKind::Module || (is_external && node.attr("defer").is_some()));
    let blocks_first_paint = kind == script::ScriptKind::Classic
        && (!is_external || (!executes_after_parsing && node.attr("async").is_none()));
    Some(PageScript {
        integrity: node.attr("integrity").unwrap_or_default(),
        node,
        source_url,
        code,
        kind,
        fetch_options,
        blocks_first_paint,
        executes_after_parsing,
    })
}

/// The kind of a script element that runs in this browser.
fn script_kind(node: &NodeRef) -> Option<script::ScriptKind> {
    let script_type = node.attr("type").unwrap_or_default();
    if script_type.trim().eq_ignore_ascii_case("module") {
        return Some(script::ScriptKind::Module);
    }
    (script::is_classic_javascript_type(&script_type) && node.attr("nomodule").is_none())
        .then_some(script::ScriptKind::Classic)
}

pub(super) fn resolve_image_url(
    node: &NodeRef,
    base_url: &str,
    environment: MediaEnvironment,
) -> Option<String> {
    let source = node
        .attr("data-src")
        .filter(|source| !source.trim().is_empty())
        .or_else(|| {
            node.attr("data-lazy-src")
                .filter(|source| !source.trim().is_empty())
        })
        .or_else(|| picture_source(node, environment))
        .or_else(|| responsive_source(node, environment))
        .or_else(|| node.attr("src"))
        .or_else(|| node.attr("href"))?;
    resolve_resource_url(base_url, source.trim())
}

pub(super) fn resolve_html_image_url(
    node: &NodeRef,
    base_url: &str,
    environment: MediaEnvironment,
) -> Option<String> {
    let source = picture_source(node, environment)
        .or_else(|| responsive_source(node, environment))
        .or_else(|| node.attr("src"))?;
    resolve_resource_url(base_url, source.trim())
}

fn picture_source(node: &NodeRef, environment: MediaEnvironment) -> Option<String> {
    if node.tag_name() != Some("img") {
        return None;
    }
    let picture = node
        .parent()
        .filter(|parent| parent.tag_name() == Some("picture"))?;
    for source in picture.children.borrow().iter() {
        if source.id() == node.id() {
            break;
        }
        if source.tag_name() != Some("source")
            || source
                .attr("media")
                .is_some_and(|media| !media_matches_for_environment(&media, environment))
            || source
                .attr("type")
                .is_some_and(|kind| !supported_image_type(&kind))
        {
            continue;
        }
        if let Some(candidate) = responsive_source(source, environment) {
            return Some(candidate);
        }
    }
    None
}

fn responsive_source(node: &NodeRef, environment: MediaEnvironment) -> Option<String> {
    let srcset = node.attr("srcset")?;
    super::responsive_images::select_source(
        &srcset,
        node.attr("sizes").as_deref(),
        node.attr("src").as_deref(),
        environment,
    )
}

pub(super) fn supported_image_type(kind: &str) -> bool {
    matches!(
        kind.split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "image/bmp"
            | "image/avif"
            | "image/jxl"
            | "image/gif"
            | "image/jpeg"
            | "image/png"
            | "image/svg+xml"
            | "image/vnd.microsoft.icon"
            | "image/webp"
            | "image/x-icon"
    )
}
