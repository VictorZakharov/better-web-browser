//! Retained layouts outlive a change of window size unless they read the axis that changed.
use super::*;

const SIZES: &str = "<style>
    html,body{margin:0}
    section{display:flow-root;padding:4px;background:#eef}
    .room{position:relative}
    .room b{position:absolute;bottom:4px;right:0}
    .moved{position:relative;top:10%}
    .grid{display:grid;grid-template-rows:50vh auto}
    .rows{display:grid;grid-template-rows:minmax(0,25%) auto}
    .tall{height:50vh}
    .quarter{width:25vw}
    .narrow{width:300px}
    .blurred{filter:drop-shadow(1vh 0 0 red)}
    .full{height:100%}
</style>
<main id=main>
  <section id=text><p>alpha beta gamma delta epsilon zeta eta theta</p></section>
  <section id=narrow class=narrow><p>alpha beta gamma delta epsilon zeta eta theta</p></section>
  <section id=room class=room><p>words</p><b>corner</b></section>
  <section id=nested><div class=room><p>words</p><i><b>corner</b></i></div></section>
  <section id=moved><p class=moved>moved words</p></section>
  <section id=grid><div class=grid><p>one</p><p>two</p></div></section>
  <section id=rows><div class=rows><p>one</p><p>two</p></div></section>
  <section id=tall><p class=tall>tall</p></section>
  <section id=quarter><p class=quarter>one two three four five six</p></section>
  <section id=blurred><p class=blurred>shadow</p></section>
  <section id=full><p class=full>full</p></section>
  <p id=loose class=room>loose <span><b>corner</b></span></p>
</main>";

fn sized(markup: &str, (width, height): (f32, f32)) -> Page {
    let mut page = Page::parse(markup, "https://example.test/");
    page.refresh_resources_for_viewport(width, height);
    page
}

fn layout_at(page: &Page, (width, height): (f32, f32), calls: &mut Counting) -> LayoutOutput {
    layout_page_with_style_viewport(page, width, height, width, calls)
}

/// Lays `page` out at `size` with what it retained and compares that with a new page's layout
/// at that size. Returns how often the first measured text.
fn assert_matches_new_page(page: &mut Page, size: (f32, f32)) -> usize {
    page.refresh_resources_for_viewport(size.0, size.1);
    let mut calls = Counting::default();
    let warm = layout_at(page, size, &mut calls);
    let retained = std::mem::take(&mut *page.layout_reuse.borrow_mut());
    let cold = layout_at(page, size, &mut Counting::default());
    *page.layout_reuse.borrow_mut() = retained;
    assert_same_output(&warm, &cold);
    calls.calls
}

#[test]
fn every_way_of_reading_the_window_size_follows_it() {
    let sizes = [
        (800.0, 600.0),
        (800.0, 900.0),
        (800.0, 300.0),
        (500.0, 300.0),
        (1000.0, 300.0),
        (800.0, 600.0),
        (640.0, 480.0),
    ];
    let mut page = sized(SIZES, sizes[0]);
    layout_at(&page, sizes[0], &mut Counting::default());
    for size in sizes.into_iter().skip(1) {
        assert_matches_new_page(&mut page, size);
        // Results kept by the previous size's pass must not hold for this one by accident.
        assert_matches_new_page(&mut page, size);
    }
}

#[test]
fn a_change_of_height_keeps_what_only_the_width_decides() {
    let mut page = sized(MARKUP, (WIDTH, HEIGHT));
    layout_at(&page, (WIDTH, HEIGHT), &mut Counting::default());
    assert_eq!(
        assert_matches_new_page(&mut page, (WIDTH, HEIGHT + 170.0)),
        0,
        "no paragraph's lines depend on the window's height"
    );
}

/// The retained layouts of `id`'s element.
fn serials(page: &Page, id: &str) -> Vec<u64> {
    let node = element(page, id).id();
    let reuse = page.layout_reuse.borrow();
    let mut serials = reuse
        .subtrees
        .iter()
        .filter(|(key, _)| key.node == node)
        .map(|(_, entry)| entry.serial)
        .collect::<Vec<_>>();
    serials.sort();
    serials
}

#[test]
fn a_change_of_width_keeps_what_a_box_of_a_set_width_contains() {
    let mut page = sized(
        "<style>div{width:300px}</style><div><p id=set>one two</p></div><p id=free>one two</p>",
        (800.0, 600.0),
    );
    layout_at(&page, (800.0, 600.0), &mut Counting::default());
    let before = (serials(&page, "set"), serials(&page, "free"));
    assert_eq!((before.0.len(), before.1.len()), (1, 1));
    assert_matches_new_page(&mut page, (700.0, 600.0));
    assert_eq!(serials(&page, "set"), before.0);
    assert_ne!(serials(&page, "free"), before.1);
}

#[test]
fn full_screen_keeps_the_layouts_of_the_page_and_of_the_element() {
    let mut page = sized(MARKUP, (WIDTH, HEIGHT));
    let document = page.dom.elements_named("html").next().unwrap();
    layout_at(&page, (WIDTH, HEIGHT), &mut Counting::default());
    // The browser reports the state first and the window's new size after it.
    for (shown, height) in [
        (true, HEIGHT),
        (true, 770.0),
        (false, 770.0),
        (false, HEIGHT),
    ] {
        document.set_fullscreen(shown);
        assert_eq!(assert_matches_new_page(&mut page, (WIDTH, height)), 0);
    }
    let others = ["intro", "media", "scroll", "raised", "form", "linked"];
    let retained = |page: &Page| others.map(|id| serials(page, id));
    let before = retained(&page);
    assert!(before.iter().all(|serials| !serials.is_empty()));
    let section = element(&page, "list");
    section.set_fullscreen(true);
    assert_matches_new_page(&mut page, (WIDTH, 770.0));
    section.set_fullscreen(false);
    assert_matches_new_page(&mut page, (WIDTH, HEIGHT));
    assert_eq!(
        retained(&page),
        before,
        "the page around the element was kept while it was not shown"
    );
}
