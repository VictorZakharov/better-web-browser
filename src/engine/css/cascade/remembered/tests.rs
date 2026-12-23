//! What keeps a style and what does not. Debug builds also cascade every kept style again.
use super::*;

const SHEET: &str = "<style>p {color:green; padding:3px} .on {letter-spacing:1px} .loud {color:red} .loud p {margin:4px}</style>";

fn refresh(dom: &Dom, styles: &mut StyleSet, root: &NodeRef) -> usize {
    let before = styles.remembered.borrow().reused;
    styles.refresh_subtrees(&dom.document, std::slice::from_ref(root), &[]);
    styles.remembered.borrow().reused - before
}

fn page(body: &str) -> (Dom, StyleSet, NodeRef) {
    let dom = dom::parse(&format!("{SHEET}<main id=root>{body}</main>"));
    let styles = StyleSet::from_dom(&dom, &[], 800.0);
    let root = dom.elements_named("main").next().unwrap();
    (dom, styles, root)
}

#[test]
fn a_class_no_descendant_reads_keeps_every_descendant_style() {
    let (dom, mut styles, root) = page("<div id=a><p id=b>1</p><p class=x>2</p></div>");
    let before = dom
        .elements_named("p")
        .map(|node| Arc::clone(&styles.styles[&node.id()]))
        .collect::<Vec<_>>();
    root.set_attr("class", "unknown");
    assert!(refresh(&dom, &mut styles, &root) >= 3);
    for (node, before) in dom.elements_named("p").zip(&before) {
        assert!(Arc::ptr_eq(before, &styles.styles[&node.id()]));
    }
}

#[test]
fn an_inherited_change_reaches_every_descendant() {
    let (dom, mut styles, root) = page("<div><p>1</p></div>");
    root.set_attr("class", "on");
    assert_eq!(refresh(&dom, &mut styles, &root), 0);
    let paragraph = dom.elements_named("p").next().unwrap();
    assert_eq!(
        styles.get(&paragraph).letter_spacing,
        styles.get(&root).letter_spacing
    );
    assert_ne!(
        styles.get(&paragraph).letter_spacing,
        ComputedStyle::initial().letter_spacing
    );
}

#[test]
fn an_own_attribute_or_a_newly_matching_rule_restyles() {
    let (dom, mut styles, root) = page("<div><p>1</p></div>");
    let paragraph = dom.elements_named("p").next().unwrap();
    paragraph.set_attr("style", "color: blue");
    refresh(&dom, &mut styles, &root);
    assert_eq!(styles.get(&paragraph).color, Color::rgb(0, 0, 255));
    paragraph.set_attr("style", "");
    root.set_attr("class", "loud");
    refresh(&dom, &mut styles, &root);
    assert_eq!(styles.get(&paragraph).color, Color::rgb(0, 128, 0));
    assert_eq!(styles.get(&paragraph).margin.top, Length::Px(4.0));
    root.set_attr("class", "");
    refresh(&dom, &mut styles, &root);
    assert_eq!(styles.get(&paragraph).margin.top, Length::Em(1.0));
}

#[test]
fn a_moved_element_takes_the_style_of_its_new_place() {
    let (dom, mut styles, root) = page("<details open><summary>s</summary></details><b>1</b>");
    let moved = dom.elements_named("b").next().unwrap();
    let details = dom.elements_named("details").next().unwrap();
    assert_ne!(styles.get(&moved).display, Display::None);
    details.remove_attr("open");
    assert!(Node::append_child(&details, moved.clone()));
    refresh(&dom, &mut styles, &root);
    assert_eq!(styles.get(&moved).display, Display::None);
}

#[test]
fn script_queries_keep_styles_across_an_unrelated_class_change() {
    let (dom, _, root) = page("<div><p>1</p></div>");
    let mut styles = StyleSet::for_computed_style_for_media_environment(
        &dom.document,
        "",
        &[],
        MediaEnvironment::new(800.0, 600.0, 1.0, false),
    );
    let paragraph = dom.elements_named("p").next().unwrap();
    styles.computed_style_for_node(&paragraph).unwrap();
    root.set_attr("class", "unknown");
    styles.clear_computed_styles();
    styles.computed_style_for_node(&paragraph).unwrap();
    assert!(styles.remembered.borrow().reused >= 2);
}
