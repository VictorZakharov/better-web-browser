//! Entering and leaving fullscreen restyles the element and the rules that use `:fullscreen`.
use super::*;
use crate::engine::invalidation::{FULLSCREEN_STATE, record_attribute_change};

/// Makes the element with id `id` fullscreen, or stops that, refreshes only the recorded change
/// and asserts every element matches a from-scratch cascade.
fn toggle(page: &mut Page, id: &str, fullscreen: bool) -> StyleRefreshStats {
    let target = Node::descendants(&page.dom.document)
        .find(|node| node.attr("id").as_deref() == Some(id))
        .expect("fullscreen target");
    target.set_fullscreen(fullscreen);
    let mut invalidation = RenderInvalidation {
        impact: MutationKind::Fullscreen.impact(),
        ..RenderInvalidation::default()
    };
    record_attribute_change(
        &mut invalidation.attribute_changes,
        &target,
        FULLSCREEN_STATE,
    );
    let stats = page.refresh_resources_after_invalidation(800.0, &invalidation);
    let fresh = page.style(800.0);
    let incremental = page.cached_style(800.0).expect("refreshed styles");
    for node in Node::descendants(&page.dom.document).filter(|node| node.element().is_some()) {
        assert!(
            incremental.styles.get(&node.id()) == fresh.styles.get(&node.id()),
            "stale style for <{}> with #{id} fullscreen: {fullscreen}",
            node.tag_name().unwrap_or_default(),
        );
    }
    stats
}

#[test]
fn a_fullscreen_change_restyles_its_subjects_not_the_document() {
    let rows = "<section><p>text <b>bold</b></p></section>".repeat(20);
    for css in [
        "",
        ":root:fullscreen nav {color:red}",
        "main:fullscreen {background:blue} main:not(:fullscreen) nav {color:green}",
        "nav:fullscreen + p {color:red}",
    ] {
        let html = format!(
            "<html id=root><style>{css}</style><body><main id=main>{rows}<nav id=nav>n</nav>\
             <p>after</p></main></body></html>"
        );
        let mut page = Page::parse(&html, "https://example.test/");
        page.refresh_resources(800.0);
        for id in ["root", "main", "nav"] {
            for fullscreen in [true, false] {
                let stats = toggle(&mut page, id, fullscreen);
                assert!(
                    stats.recomputed_styles < 45,
                    "{css} #{id}: {}",
                    stats.recomputed_styles
                );
            }
        }
    }
}
