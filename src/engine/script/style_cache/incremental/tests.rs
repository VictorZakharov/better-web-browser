use super::*;

const CSS: &str = "<style>
    .on{color:red}.on .leaf{color:blue}.on + p{color:lime}li:last-child{color:teal}
    main:has(.flag) aside{color:purple}ul:empty{color:gray}[data-x] span{color:navy}
    #sized[width='7']{color:olive}.gen::before{content:'x';color:maroon}
    </style>";
const BODY: &str = "<main id=main><div id=a><span id=leaf class=leaf>t</span></div><p id=p></p>
    <ul id=ul><li id=one>1</li></ul><aside id=aside><b id=deep>b</b></aside>
    <canvas id=sized></canvas></main><footer id=footer><i id=far>i</i></footer>";

fn fixture() -> HostState {
    let dom = crate::engine::dom::parse(&format!("{CSS}{BODY}"));
    HostState::new(
        dom.document,
        "https://example.test/",
        "UTF-8",
        Rc::new(module_loader::WebModuleLoader::new()),
    )
}

fn by_id(state: &HostState, id: &str) -> NodeRef {
    Node::descendants(&state.document)
        .find(|node| node.attr("id").as_deref() == Some(id))
        .unwrap()
}

fn colors(state: &mut HostState) -> Vec<(String, Option<String>)> {
    Node::descendants(&state.document.clone())
        .filter(|node| node.element().is_some())
        .map(|node| {
            let name = node.attr("id").unwrap_or_default();
            (name, state.computed_style_property(&node, "color"))
        })
        .collect()
}

/// The incremental cache must agree with one computed from nothing.
fn assert_fresh(state: &mut HostState, step: &str) {
    let incremental = colors(state);
    state.computed_styles = None;
    assert_eq!(incremental, colors(state), "{step}");
}

fn set(state: &mut HostState, id: &str, name: &str, value: &str) {
    let node = by_id(state, id);
    let old = node.attr("class").unwrap_or_default();
    node.set_attr(name, value);
    match crate::engine::invalidation::changed_class_tokens(&old, value) {
        Some(tokens) if name == "class" => state.record_class_mutation(&node, tokens, true),
        _ => state.record_mutation(Some(&node), MutationKind::Attribute(name)),
    }
}

#[test]
fn incremental_styles_equal_a_fresh_cascade_after_each_kind_of_change() {
    let mut state = fixture();
    colors(&mut state);
    for (id, name, value) in [
        ("a", "class", "on"),
        ("a", "class", ""),
        ("a", "class", "on gen"),
        ("a", "data-x", "1"),
        ("sized", "width", "7"),
        ("far", "style", "color:orange"),
        ("deep", "class", "flag"),
        ("deep", "class", ""),
        ("main", "style", "--v:1;color:brown"),
    ] {
        set(&mut state, id, name, value);
        assert_fresh(&mut state, &format!("{id} {name}={value}"));
    }
    let list = by_id(&state, "ul");
    let added = Node::create_element("li");
    assert!(Node::append_child(&list, added.clone()));
    state.record_mutation(Some(&list), MutationKind::ChildList);
    assert_fresh(&mut state, "append");
    let one = by_id(&state, "one");
    for child in [one, added] {
        Node::remove_from_parent(&child);
        state.record_removed_subtree(&child);
        state.record_mutation(Some(&list), MutationKind::ChildList);
        assert_fresh(&mut state, "remove");
    }
}

#[test]
fn a_local_change_keeps_unrelated_styles_cached() {
    let mut state = fixture();
    colors(&mut state);
    let count = |state: &HostState| state.computed_styles.as_ref().unwrap().1.styles.len();
    let all = count(&state);
    set(&mut state, "far", "style", "color:orange");
    state.apply_script_style_changes();
    assert!(count(&state) >= all - 3, "{} of {all}", count(&state));
    let far = by_id(&state, "far");
    let color = state.computed_style_property(&far, "color");
    assert_eq!(color.as_deref(), Some("rgb(255, 165, 0)"));
}

#[test]
fn an_unrecorded_change_drops_every_style() {
    let mut state = fixture();
    colors(&mut state);
    by_id(&state, "a").set_attr("class", "on");
    state.apply_script_style_changes();
    assert!(state.computed_styles.as_ref().unwrap().1.styles.is_empty());
    assert_fresh(&mut state, "unrecorded");
}

#[test]
fn detached_and_reinserted_nodes_are_restyled() {
    let mut state = fixture();
    let node = Node::create_element("em");
    node.set_attr("class", "on");
    let color = |state: &mut HostState, node: &NodeRef| {
        state.computed_style_property(node, "color").unwrap()
    };
    assert_eq!(color(&mut state, &node), "rgb(255, 0, 0)");
    node.set_attr("class", "");
    let main = by_id(&state, "footer");
    main.set_attr("style", "color:green");
    state.record_mutation(Some(&main), MutationKind::Attribute("style"));
    assert!(Node::append_child(&main, node.clone()));
    state.record_mutation(Some(&main), MutationKind::ChildList);
    assert_eq!(color(&mut state, &node), "rgb(0, 128, 0)");
    assert_fresh(&mut state, "reinserted");
}

#[test]
fn an_unchanged_animation_snapshot_is_delivered_once() {
    let dom = crate::engine::dom::parse(
        "<style>@keyframes move{to{left:9px}}.moves{animation:move 2s}</style>
        <p id=a class=moves>a</p><p id=b>b</p>",
    );
    let mut state = HostState::new(
        dom.document,
        "https://example.test/",
        "UTF-8",
        Rc::new(module_loader::WebModuleLoader::new()),
    );
    let animated = |value: JsValue| match value {
        JsValue::Array(entries) => Some(entries.len()),
        _ => None,
    };
    assert_eq!(
        animated(state.changed_css_animation_snapshot(false)),
        Some(1)
    );
    set(&mut state, "b", "title", "unrelated");
    assert_eq!(animated(state.changed_css_animation_snapshot(true)), None);
    // A caller whose last update was interrupted has not applied it.
    assert_eq!(
        animated(state.changed_css_animation_snapshot(false)),
        Some(1)
    );
    // Elements that did not animate before are candidates again after a change.
    set(&mut state, "b", "class", "moves");
    assert_eq!(
        animated(state.changed_css_animation_snapshot(true)),
        Some(2)
    );
    set(&mut state, "a", "class", "");
    assert_eq!(
        animated(state.changed_css_animation_snapshot(true)),
        Some(1)
    );
}

#[test]
fn another_window_size_keeps_the_styles_it_cannot_change() {
    let mut state = fixture();
    let sheet = "<style>
        #deep{width:10vw}#one{color:red}#p::before{content:'x';width:5vh}
        #far{color:rgb(1,2,var(--n))}
        @media (min-width:900px){#a{color:lime}#a > *{color:navy}}
        @media (min-width:900px){#ul{animation:spin 1s}}
        @keyframes spin{to{color:red}}
        </style>";
    let head = Node::descendants(&state.document)
        .find(|node| node.tag_name() == Some("head"))
        .unwrap();
    Node::replace_inner_html(&head, &format!("{CSS}{sheet}"), true);
    state.record_mutation(Some(&head), MutationKind::Stylesheet);
    let environment = state.media_environment;
    let sized = |width, height| environment.with_viewport(width, height);
    let animated = |state: &mut HostState| match state.css_animation_snapshot() {
        JsValue::Array(animations) => animations.len(),
        _ => unreachable!("a snapshot is an array"),
    };
    state.change_media_environment(sized(800.0, 600.0));
    colors(&mut state);
    assert_eq!(animated(&mut state), 0);
    let cached = |state: &HostState| state.computed_styles.as_ref().unwrap().1.styles.len();
    let before = cached(&state);

    // No rule depends on this size, and one element uses the viewport.
    state.change_media_environment(sized(820.0, 500.0));
    assert_eq!(cached(&state), before - 1);
    let deep = by_id(&state, "deep");
    assert_eq!(
        state.computed_style_property(&deep, "width").as_deref(),
        Some("82px")
    );
    assert_fresh(&mut state, "resized");

    // A class change that is still pending meets rules that the new size turns on.
    set(&mut state, "a", "class", "on");
    state.change_media_environment(sized(1000.0, 500.0));
    assert!(
        cached(&state) > before / 3,
        "only the class change drops styles"
    );
    assert_eq!(animated(&mut state), 1);
    assert_fresh(&mut state, "past the breakpoint");
    state.change_media_environment(sized(800.0, 500.0));
    assert_eq!(animated(&mut state), 0);
    assert_fresh(&mut state, "back again");
}
