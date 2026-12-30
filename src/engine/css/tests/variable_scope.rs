use crate::engine::Page;

/// The `--b` of an ancestor was computed with the ancestor's `--a`. Redefining `--a` further
/// down does not change it, unless `--b` is declared there too.
#[test]
fn descendants_inherit_a_variable_with_its_references_resolved() {
    let page = Page::parse(
        "<style>:root{--a:14px;--b:var(--a)} .s{--a:18px} .t{--a:18px;--b:var(--a)} p{font-size:var(--b)}</style>\
         <p></p><div class=s><p></p></div><div class=t><p></p></div>",
        "https://example.test/",
    );
    let styles = page.style(800.0);
    let sizes = page
        .dom
        .elements_named("p")
        .map(|node| styles.get(&node).font_size)
        .collect::<Vec<_>>();
    assert_eq!(sizes, [14.0, 14.0, 18.0]);
}

/// Each of these expands to almost a megabyte from a few bytes of style.
#[test]
fn the_expanded_variables_of_one_element_share_a_size_limit() {
    let copies = (0..12)
        .map(|index| format!("--c{index}:var(--big);"))
        .collect::<String>();
    let page = Page::parse(
        &format!("<p style='--big:{};{copies}'></p>", "x".repeat(900_000)),
        "https://example.test/",
    );
    let paragraph = page.dom.elements_named("p").next().unwrap();
    let styles = page.style(800.0);
    let kept = (0..12)
        .filter(|index| {
            styles
                .get(&paragraph)
                .custom_properties
                .contains_key(&format!("--c{index}"))
        })
        .count();
    assert_eq!(kept, 4);
}

/// A variable that cannot be computed has no value, so a fallback applies. An empty value is one.
#[test]
fn an_unresolvable_variable_leaves_the_fallback_to_its_users() {
    let page = Page::parse(
        "<style>:root{--missing:var(--none);--loop:var(--loop);--empty:var(--none,)}\
         .a{font-size:var(--missing,21px)} .b{font-size:var(--loop,22px)} .c{font-size:var(--empty) 23px}</style>\
         <p class=a></p><p class=b></p><p class=c></p>",
        "https://example.test/",
    );
    let styles = page.style(800.0);
    let sizes = page
        .dom
        .elements_named("p")
        .map(|node| styles.get(&node).font_size)
        .collect::<Vec<_>>();
    assert_eq!(sizes, [21.0, 22.0, 23.0]);
}
