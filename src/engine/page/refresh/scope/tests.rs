use crate::engine::dom::{Node, NodeId, NodeRef};
use crate::engine::invalidation::{MutationKind, RenderInvalidation};
use crate::engine::page::{Page, PageResource};

const CSS: &str = r#"<style>
    @font-face {font-family:Subset;src:url(upper.woff);unicode-range:U+41-5A}
    @font-face {font-family:Subset;src:url(lower.woff);unicode-range:U+61-7A}
    @font-face {font-family:Subset;src:url(digits.woff);unicode-range:U+30-39}
    body {font-family:Subset}
</style>"#;

fn page(body: &str) -> Page {
    let mut page = Page::parse(&format!("{CSS}{body}"), "https://example.test/");
    page.refresh_resources(800.0);
    page
}

fn by_id(page: &Page, id: &str) -> NodeRef {
    Node::descendants(&page.dom.document)
        .find(|node| node.attr("id").as_deref() == Some(id))
        .expect("element")
}

fn refresh(page: &mut Page, kind: MutationKind, root: NodeId) {
    let invalidation = RenderInvalidation {
        impact: kind.impact(),
        mutation_count: 1,
        roots: vec![root],
        ..RenderInvalidation::default()
    };
    page.refresh_resources_after_invalidation(800.0, &invalidation);
}

fn fonts(page: &Page) -> Vec<&str> {
    page.resources
        .iter()
        .filter_map(|resource| match resource {
            PageResource::Font { url, .. } => url.rsplit('/').next(),
            _ => None,
        })
        .collect()
}

/// Identifies the drawing's current source, styles and fonts.
fn drawing(page: &Page, id: NodeId) -> Option<u64> {
    page.inline_svgs.versions.get(&id).copied()
}

#[test]
fn a_bounded_refresh_requests_the_fonts_of_changed_and_revealed_text() {
    let mut page = page("<p id=text>abc</p><div id=box style='display:none'><b>ABC</b></div>");
    assert_eq!(fonts(&page), ["lower.woff"]);

    let text = by_id(&page, "text");
    Node::set_text_content(&text, "123");
    refresh(&mut page, MutationKind::CharacterData, text.id());
    assert_eq!(fonts(&page), ["lower.woff", "digits.woff"]);

    // A change below a hidden element renders no text, and needs no font yet.
    let hidden = by_id(&page, "box");
    refresh(&mut page, MutationKind::Attribute("title"), hidden.id());
    assert_eq!(fonts(&page), ["lower.woff", "digits.woff"]);

    hidden.set_attr("style", "display:block");
    refresh(&mut page, MutationKind::Attribute("style"), hidden.id());
    assert_eq!(fonts(&page), ["lower.woff", "digits.woff", "upper.woff"]);
}

#[test]
fn a_bounded_refresh_redraws_only_drawings_the_change_can_reach() {
    let mut page = page(
        "<p id=text>abc</p><div id=box style='color:#f00'>\
         <svg id=art width=2 height=2><rect width=2 height=2 fill=currentColor /></svg></div>",
    );
    let art = by_id(&page, "art");
    let red = drawing(&page, art.id()).expect("the first pass draws it");

    let text = by_id(&page, "text");
    text.set_attr("style", "color:#00f");
    refresh(&mut page, MutationKind::Attribute("style"), text.id());
    assert_eq!(drawing(&page, art.id()), Some(red));

    let parent = by_id(&page, "box");
    parent.set_attr("style", "color:#00f");
    refresh(&mut page, MutationKind::Attribute("style"), parent.id());
    let blue = drawing(&page, art.id()).expect("still drawn");
    assert_ne!(blue, red);

    Node::remove_child(&parent, &art);
    page.refresh_resources_after_invalidation(
        800.0,
        &RenderInvalidation {
            impact: MutationKind::ChildList.impact(),
            mutation_count: 1,
            roots: vec![parent.id()],
            removed_nodes: vec![art.id()],
            ..RenderInvalidation::default()
        },
    );
    assert_eq!(
        drawing(&page, art.id()),
        None,
        "a removed drawing is dropped"
    );
}
