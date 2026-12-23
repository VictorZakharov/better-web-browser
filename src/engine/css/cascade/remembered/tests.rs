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

const INTERFACE: &str = "<style>:root {--ui:1; --ink:green; --edge:calc(var(--ui) * 2px)} .scaled {width:calc(var(--ui) * 10px)} .nested {margin:var(--edge)} .ink {color:var(--ink)} .tall {height:50vh} .via {--h:10vw} .via p {padding:var(--h)} .plain {padding:3px} .plain::before {content:'x'; color:var(--ink)} .plain::after {content:'y'; width:5vw} @media (max-width:500px) {.plain {padding:9px}} svg {fill:var(--ink)}</style>";

fn interface() -> (Dom, StyleSet) {
    let dom = dom::parse(&format!(
        "{INTERFACE}<main><p class=scaled>1</p><p class=nested>2</p><p class=ink>3</p><p class=tall>4</p><div class=via><p>5</p></div><p class=plain>6<b>7</b></p><svg width=5><g></g></svg></main>"
    ));
    let styles = StyleSet::from_sources_for_viewport(&dom, "", &[], 800.0, 600.0);
    (dom, styles)
}

/// Restyles for a viewport and returns how many styles were kept.
fn resize(dom: &Dom, styles: &mut StyleSet, width: f32, height: f32) -> usize {
    let before = styles.remembered.borrow().reused;
    styles.refresh_rules_after_invalidation(
        dom,
        "",
        &[],
        MediaEnvironment::new(width, height, 1.0, false),
        &crate::engine::invalidation::RenderInvalidation::full(dom.document.id()),
    );
    styles.remembered.borrow().reused - before
}

fn assert_matches_a_new_cascade(dom: &Dom, styles: &StyleSet, width: f32, height: f32) {
    let fresh = StyleSet::from_sources_for_viewport(dom, "", &[], width, height);
    for node in Node::descendants(&dom.document) {
        assert_eq!(styles.get(&node), fresh.get(&node), "{:?}", node.tag_name());
        for pseudo in [PseudoElement::Before, PseudoElement::After] {
            let key = (node.id(), pseudo);
            assert_eq!(
                styles.pseudo_styles.get(&key),
                fresh.pseudo_styles.get(&key)
            );
        }
    }
}

#[test]
fn a_resize_restyles_only_what_used_the_viewport() {
    let (dom, mut styles) = interface();
    let rules = std::rc::Rc::clone(&styles.compiled);
    let before = styles.styles.clone();
    for (width, height) in [(1000.0, 600.0), (1000.0, 900.0), (800.0, 600.0)] {
        assert!(resize(&dom, &mut styles, width, height) >= 8);
        assert!(std::rc::Rc::ptr_eq(&rules, &styles.compiled));
        assert_matches_a_new_cascade(&dom, &styles, width, height);
    }
    let kept = |class: &str| {
        let node = Node::descendants(&dom.document)
            .find(|node| node.attr("class").as_deref() == Some(class))
            .unwrap();
        Arc::ptr_eq(&before[&node.id()], &styles.styles[&node.id()])
    };
    assert!(kept("scaled") && kept("ink") && kept("plain") && !kept("tall"));
}

#[test]
fn a_resize_across_a_breakpoint_takes_the_other_rules() {
    let (dom, mut styles) = interface();
    for width in [500.0, 501.0, 400.0] {
        // Only the paragraph in the query, and what uses the width, take a cascade.
        assert!(resize(&dom, &mut styles, width, 600.0) >= 7);
        assert_matches_a_new_cascade(&dom, &styles, width, 600.0);
    }
}

#[test]
fn a_root_variable_restyles_only_what_refers_to_it() {
    let (dom, mut styles) = interface();
    let root = dom.elements_named("html").next().unwrap();
    for (declaration, at_least) in [("--ui:2", 7), ("--ui:2;--unread:1", 9), ("--ink:red", 5)] {
        root.set_attr("style", declaration);
        assert!(
            refresh(&dom, &mut styles, &root) >= at_least,
            "{declaration}"
        );
        assert_matches_a_new_cascade(&dom, &styles, 800.0, 600.0);
    }
    // An inherited property beside the variable reaches everything.
    root.set_attr("style", "--ui:3;letter-spacing:1px");
    assert_eq!(refresh(&dom, &mut styles, &root), 0);
    assert_matches_a_new_cascade(&dom, &styles, 800.0, 600.0);
}

#[test]
fn script_queries_keep_styles_across_a_resize() {
    let (dom, _) = interface();
    let environment = |width| MediaEnvironment::new(width, 600.0, 1.0, false);
    let mut styles = StyleSet::for_computed_style_for_media_environment(
        &dom.document,
        "",
        &[],
        environment(800.0),
    );
    let nodes = dom.elements_named("p").collect::<Vec<_>>();
    for width in [800.0, 1000.0, 400.0] {
        styles.change_environment(&dom.document, "", &[], environment(width));
        let kept = nodes
            .iter()
            .filter(|node| styles.style_if_computed(node).is_some())
            .count();
        let fresh = StyleSet::from_sources_for_viewport(&dom, "", &[], width, 600.0);
        for node in &nodes {
            assert_eq!(styles.computed_style_for_node(node), Some(fresh.get(node)));
        }
        if width == 1000.0 {
            assert!(kept >= 5, "{kept}");
        }
    }
}

#[test]
fn a_fork_continues_with_the_styles_its_origin_remembers() {
    let (dom, mut styles) = interface();
    let mut fork = styles.fork();
    assert!(resize(&dom, &mut fork, 1000.0, 600.0) >= 8);
    assert_matches_a_new_cascade(&dom, &fork, 1000.0, 600.0);
    // The origin then takes even the styles that the fork computed for this size.
    assert!(resize(&dom, &mut styles, 1000.0, 600.0) >= 10);
    assert_matches_a_new_cascade(&dom, &styles, 1000.0, 600.0);
}

#[test]
fn children_keep_their_styles_when_a_parent_changes_what_they_do_not_inherit() {
    let dom = dom::parse(
        "<style>p {width:5px} .take {width:inherit}</style><table><tr valign=top><td>1</table><main><p>1</p><p class=take>2</p><p>3<b>4</b></p></main>",
    );
    let mut styles = StyleSet::from_sources_for_viewport(&dom, "", &[], 800.0, 600.0);
    let main = dom.elements_named("main").next().unwrap();
    // The two plain paragraphs share one style.
    for (style, kept) in [
        ("width:50px", 2),
        ("width:60px;height:1px", 2),
        ("width:60px;color:red", 0),
        ("width:60px;color:red;zoom:2", 2),
        ("width:70px;color:red;zoom:2", 2),
    ] {
        main.set_attr("style", style);
        assert_eq!(refresh(&dom, &mut styles, &main), kept, "{style}");
        assert_matches_a_new_cascade(&dom, &styles, 800.0, 600.0);
    }
    let row = dom.elements_named("tr").next().unwrap();
    row.set_attr("valign", "bottom");
    refresh(&dom, &mut styles, &row);
    assert_matches_a_new_cascade(&dom, &styles, 800.0, 600.0);
}

#[test]
fn a_new_stylesheet_keeps_the_styles_it_does_not_match() {
    let (dom, mut styles) = interface();
    let style = dom.elements_named("style").next().unwrap();
    let added = Node::create_element("style");
    Node::set_text_content(&added, ".ink {margin:1px}");
    Node::insert_before(&style.parent().unwrap(), added, &style);
    assert!(resize(&dom, &mut styles, 800.0, 600.0) >= 9);
    assert_matches_a_new_cascade(&dom, &styles, 800.0, 600.0);
}

#[test]
fn a_zoomed_parent_snaps_borders_again_and_keeps_the_rest() {
    let dom = dom::parse(
        "<style>i {border:3px solid} u {zoom:2} button {font:inherit; color:inherit}</style><main><p>1</p><i>2<b>3</b></i><u>4<s>5</s></u><button>6</button></main>",
    );
    let mut styles = StyleSet::from_sources_for_viewport(&dom, "", &[], 800.0, 600.0);
    let main = dom.elements_named("main").next().unwrap();
    for style in ["zoom:1.1", "zoom:.89;width:1px", ""] {
        main.set_attr("style", style);
        assert_eq!(refresh(&dom, &mut styles, &main), 6, "{style}");
        assert_matches_a_new_cascade(&dom, &styles, 800.0, 600.0);
    }
    // `font: inherit` only names what is inherited anyway.
    main.set_attr("style", "height:9px");
    assert_eq!(refresh(&dom, &mut styles, &main), 6);
}

/// A resize that names no other change, as the renderer reports one.
fn resize_alone(dom: &Dom, styles: &mut StyleSet, width: f32, height: f32) -> StyleRefreshStats {
    styles.refresh_rules_after_invalidation(
        dom,
        "",
        &[],
        MediaEnvironment::new(width, height, 1.0, false),
        &crate::engine::invalidation::RenderInvalidation {
            rebuild_style_rules: true,
            ..Default::default()
        },
    )
}

#[test]
fn a_resize_alone_visits_only_what_used_the_viewport() {
    let (dom, mut styles) = interface();
    // `.tall`, `.via` with its children, and `.plain` for its generated box. The sizes below
    // 500px also reach `.plain` through the query.
    for (width, height) in [
        (1000.0, 600.0),
        (1000.0, 900.0),
        (500.0, 700.0),
        (800.0, 600.0),
    ] {
        let stats = resize_alone(&dom, &mut styles, width, height);
        assert!(stats.recomputed_styles <= 8, "{width}: {stats:?}");
        assert!(stats.layout_changed && stats.non_deferable_paint_changes);
        assert_matches_a_new_cascade(&dom, &styles, width, height);
    }
}

#[test]
fn a_resize_alone_reaches_everything_below_a_root_font_size() {
    let dom = dom::parse(
        "<style>html {font-size:2vw} p {margin:1rem} b {width:3px}</style><main><p>1<b>2</b></p></main>",
    );
    let mut styles = StyleSet::from_sources_for_viewport(&dom, "", &[], 800.0, 600.0);
    for width in [1000.0, 640.0] {
        resize_alone(&dom, &mut styles, width, 600.0);
        assert_matches_a_new_cascade(&dom, &styles, width, 600.0);
    }
}

#[test]
fn an_inherited_change_does_not_hide_an_own_change_below_it() {
    let (dom, mut styles) = interface();
    let root = dom.elements_named("html").next().unwrap();
    let below = Node::descendants(&dom.document)
        .find(|node| node.attr("class").as_deref() == Some("nested"))
        .unwrap();
    let steps = [
        ("--ui:2", "ink"),
        ("--ui:3;zoom:2", "tall"),
        ("--ink:red", "nested"),
    ];
    for (style, class) in steps {
        root.set_attr("style", style);
        below.set_attr("class", class);
        styles.refresh_subtrees_after_invalidation(
            &dom.document,
            &[],
            &[root.clone(), below.clone()],
            &[],
            crate::engine::invalidation::MutationKind::Attribute("class").impact(),
        );
        assert_matches_a_new_cascade(&dom, &styles, 800.0, 600.0);
    }
}

#[test]
fn texts_keep_their_style_until_their_parent_changes() {
    let (dom, mut styles, root) = page("<p>1</p><p>2</p>");
    let texts = dom
        .elements_named("p")
        .map(|node| node.children.borrow()[0].clone())
        .collect::<Vec<_>>();
    let before = Arc::clone(&styles.styles[&texts[0].id()]);
    assert!(Arc::ptr_eq(&before, &styles.styles[&texts[1].id()]));
    refresh(&dom, &mut styles, &root);
    assert!(Arc::ptr_eq(&before, &styles.styles[&texts[0].id()]));
    root.set_attr("class", "loud on");
    refresh(&dom, &mut styles, &root);
    assert_matches_a_new_cascade(&dom, &styles, 800.0, 800.0);
}
