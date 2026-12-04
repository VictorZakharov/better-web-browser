//! Element ownership of resource completion events, independent of URL fetch deduplication.
use super::*;

impl Page {
    /// Load obligations for the resource paths this page loader currently admits. Lazy images
    /// do not delay window load; an eager owner or CSS use of the same URL still does.
    /// https://html.spec.whatwg.org/multipage/embedded-content.html#attr-img-loading
    pub(crate) fn document_load_resources(&self) -> std::collections::HashSet<PageResource> {
        let mut blockers = self
            .resources
            .iter()
            .filter(|resource| {
                !matches!(
                    resource,
                    PageResource::Image { .. }
                        | PageResource::Preload { .. }
                        | PageResource::Prefetch { .. }
                        | PageResource::OriginHint { .. }
                )
            })
            .cloned()
            .collect::<std::collections::HashSet<_>>();
        for element in self.resource_elements().iter() {
            let Some(node) = element.node() else {
                continue;
            };
            if (matches!(node.tag_name(), Some("img" | "image"))
                || node.tag_name() == Some("input")
                    && node
                        .attr("type")
                        .is_some_and(|kind| kind.eq_ignore_ascii_case("image")))
                && !node
                    .attr("loading")
                    .is_some_and(|value| value.eq_ignore_ascii_case("lazy"))
                && let Some(resource) = &element.key
            {
                blockers.insert(resource.clone());
            }
        }
        // Read only already-computed styles: tracking loading must not hydrate hidden trees.
        if let Some((_, _, styles)) = &self.cached_styles {
            let generated = styles.generated_style_values();
            for style in styles
                .styles
                .values()
                .map(Arc::as_ref)
                .chain(generated)
                .filter(|style| {
                    style.display != super::super::css::Display::None && style.visibility
                })
            {
                for url in style.background_image.urls().chain(style.mask_image.urls()) {
                    blockers.insert(PageResource::Image { url: url.clone() });
                }
            }
        }
        blockers
    }

    pub(crate) fn resource_event_key(&self, node: &NodeRef) -> Option<PageResource> {
        match node.tag_name()? {
            "link"
                if node.attr("rel").is_some_and(|rel| {
                    rel.split_ascii_whitespace().any(|token| {
                        token.eq_ignore_ascii_case("preload")
                            || token.eq_ignore_ascii_case("modulepreload")
                    })
                }) =>
            {
                super::link_preloads::discover_link_preload(
                    node,
                    &self.base_url,
                    self.media_environment,
                )
            }
            "link"
                if node.attr("rel").is_some_and(|rel| {
                    rel.split_ascii_whitespace()
                        .any(|token| token.eq_ignore_ascii_case("stylesheet"))
                }) =>
            {
                node.attr("href")
                    .filter(|href| !href.trim().is_empty())
                    .and_then(|href| super::super::css::imports::resolve(&self.base_url, &href))
                    .map(|url| PageResource::Stylesheet { url })
            }
            "link"
                if node.attr("rel").is_some_and(|rel| {
                    rel.split_ascii_whitespace()
                        .any(|token| token.eq_ignore_ascii_case("prefetch"))
                }) =>
            {
                super::resource_hints::discover_link_hints(node, &self.source_url, &self.base_url)
                    .into_iter()
                    .find(|resource| matches!(resource, PageResource::Prefetch { .. }))
            }
            "img" | "image" => self.image_url(node).map(|url| PageResource::Image { url }),
            "input"
                if node
                    .attr("type")
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("image")) =>
            {
                self.image_url(node).map(|url| PageResource::Image { url })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_hints_do_not_delay_the_document_load_event() {
        let page = Page::parse(
            "<link rel=preconnect href='https://cdn.example.test/asset'>",
            "https://example.test/page",
        );
        assert!(
            page.resources
                .iter()
                .any(|resource| { matches!(resource, PageResource::OriginHint { .. }) })
        );
        assert!(page.document_load_resources().is_empty());
    }

    #[test]
    fn document_prefetch_has_link_owner_but_does_not_block_current_document_load() {
        let page = Page::parse(
            "<link rel=prefetch href='/next'>",
            "https://example.test/current",
        );
        let link = page.dom.elements_named("link").next().unwrap();
        let prefetch = PageResource::Prefetch {
            url: "https://example.test/next".into(),
            mode: crate::fetch::RequestMode::NoCors,
            credentials: crate::fetch::CredentialsMode::Include,
            referrer_policy: crate::fetch::ReferrerPolicy::StrictOriginWhenCrossOrigin,
        };
        assert_eq!(page.resource_event_key(&link), Some(prefetch.clone()));
        assert!(page.resources.contains(&prefetch));
        assert!(!page.document_load_resources().contains(&prefetch));
    }

    #[test]
    fn css_use_of_a_lazy_image_url_still_delays_load_without_hydrating_more_styles() {
        let mut page = Page::parse_scripted(
            "<body><img loading=LaZy src=/shared.svg><div id=background></div></body>",
            "https://example.test/",
        );
        let image = PageResource::Image {
            url: "https://example.test/shared.svg".into(),
        };
        page.refresh_resources_for_viewport(800.0, 600.0);
        assert!(!page.document_load_resources().contains(&image));
        page.add_stylesheet("#background { background-image: url(/shared.svg); }".into());
        page.refresh_resources_for_viewport(800.0, 600.0);
        let style_count = page.cached_styles.as_ref().unwrap().2.styles.len();
        assert!(page.document_load_resources().contains(&image));
        assert_eq!(
            page.cached_styles.as_ref().unwrap().2.styles.len(),
            style_count
        );
    }
}
