use super::*;
use crate::engine::StyleRefreshStats;
use crate::engine::invalidation::MutationKind;
use crate::engine::layout::test_support::FixedMeasurer;

const STYLE: &str = "body{margin:0}#port{position:relative;overflow:hidden;width:300px;height:200px}\
    #group{--x:4px;position:absolute;left:20px;top:90px;width:120px;height:100px;background:red;\
    will-change:transform;transform:translate(var(--x),3px)}\
    #inner{margin:10px;height:30px;background:blue}";

fn page(extra: &str) -> Page {
    let mut page = Page::parse(
        &format!(
            "<!doctype html><style>{STYLE}{extra}</style><main id=port><div id=group>\
             <div id=inner>text <b>nested</b></div></div></main><aside id=aside>after</aside>"
        ),
        "https://example.test/",
    );
    page.refresh_resources_for_viewport(800., 600.);
    page
}

fn node(page: &Page, id: &str) -> NodeRef {
    Node::composed_descendants(&page.dom.document)
        .find(|node| node.attr("id").as_deref() == Some(id))
        .unwrap()
}

/// Applies `changes` to inline styles and returns whether `retained` followed without layout.
fn refresh(
    page: &mut Page,
    retained: &mut LayoutOutput,
    changes: &[(&str, &str)],
) -> (bool, StyleRefreshStats) {
    let mut roots = Vec::new();
    for (id, style) in changes {
        let target = node(page, id);
        target.set_attr("style", style);
        roots.push(target.id());
    }
    let invalidation = RenderInvalidation {
        roots,
        impact: MutationKind::Attribute("style").impact(),
        mutation_count: changes.len(),
        ..Default::default()
    };
    let stats =
        page.refresh_layout_styles_after_invalidation_for_viewport(800., 600., &invalidation);
    let moved = retained.try_refresh_transforms(page, [800., 600., 800.], &invalidation, &stats);
    (moved, stats)
}

fn near(left: RectF, right: RectF) -> bool {
    [
        left.x - right.x,
        left.y - right.y,
        left.width - right.width,
        left.height - right.height,
    ]
    .iter()
    .all(|difference| difference.abs() < 0.01)
}

fn assert_same_as_layout(page: &Page, retained: &LayoutOutput, case: &str) {
    let full = layout_page(page, 800., 600., &mut FixedMeasurer);
    assert_eq!(retained.items, full.items, "{case}");
    assert_eq!(retained.content_height, full.content_height, "{case}");
    assert_eq!(retained.node_paint_order, full.node_paint_order, "{case}");
    assert_eq!(retained.node_bounds.len(), full.node_bounds.len(), "{case}");
    for (id, rect) in &full.node_bounds {
        assert!(near(retained.node_bounds[id], *rect), "{case}");
        let text = |layout: &LayoutOutput| layout.fragments.element(*id).unwrap_or_default();
        let (moved, expected) = (text(retained), text(&full));
        assert_eq!(moved.len(), expected.len(), "{case}");
        assert!(
            moved.iter().zip(expected).all(|(a, b)| near(*a, b)),
            "{case}"
        );
    }
    for (id, scroll) in &full.scroll_boxes {
        let moved = &retained.scroll_boxes[id];
        assert!(
            (moved.content_width - scroll.content_width).abs() < 0.01,
            "{case}"
        );
        assert!(
            (moved.content_height - scroll.content_height).abs() < 0.01,
            "{case}"
        );
    }
    let hits = |layout: &LayoutOutput, x, y| {
        HitTestSnapshot::from_layout(layout, &page.dom.document)
            .elements_at(x, y)
            .iter()
            .map(|node| node.id())
            .collect::<Vec<_>>()
    };
    for x in (5..320).step_by(21) {
        for y in (5..240).step_by(17) {
            let (x, y) = (x as f32, y as f32);
            assert_eq!(hits(retained, x, y), hits(&full, x, y), "{case} at {x},{y}");
        }
    }
}

#[test]
fn moved_groups_match_a_full_layout() {
    let mut page = page("");
    let mut retained = layout_page(&page, 800., 600., &mut FixedMeasurer);
    // The last ones move the group past its port's lower edge and back.
    for style in [
        "--x:30px",
        "--x:-12.5px",
        "transform:translate(0,0)",
        "transform:translate(10%,-20%)",
        "translate:5px 4px",
        "transform:translate3d(calc(var(--x) * -.35),2px,0)",
        "transform:translate(0,60px)",
        "transform:translate(170px,-40px)",
    ] {
        let (moved, stats) = refresh(&mut page, &mut retained, &[("group", style)]);
        assert!(moved, "{style}: {stats:?}");
        assert_same_as_layout(&page, &retained, style);
    }
}

#[test]
fn a_variable_nothing_paints_with_keeps_the_layout() {
    let mut page = page("");
    let mut retained = layout_page(&page, 800., 600., &mut FixedMeasurer);
    let (moved, _) = refresh(&mut page, &mut retained, &[("aside", "--unused:3px")]);
    assert!(moved);
    assert_same_as_layout(&page, &retained, "variable");
}

#[test]
fn a_variable_moves_the_groups_that_inherit_it() {
    let mut page = page(
        "#group{transform:none}#inner,b{display:block;will-change:transform}\
         #inner{transform:translate(var(--by,1px),0)}",
    );
    let mut retained = layout_page(&page, 800., 600., &mut FixedMeasurer);
    for style in ["--by:20px", "--by:-3px"] {
        let (moved, stats) = refresh(&mut page, &mut retained, &[("group", style)]);
        assert!(moved, "{stats:?}");
        assert_same_as_layout(&page, &retained, style);
    }
}

#[test]
fn generated_boxes_that_inherit_the_variable_stay_as_they_are() {
    let mut page = page("#group::before{content:'';position:absolute;width:3px;height:5px}");
    let mut retained = layout_page(&page, 800., 600., &mut FixedMeasurer);
    let (moved, stats) = refresh(&mut page, &mut retained, &[("group", "--x:30px")]);
    assert!(moved, "{stats:?}");
    assert_same_as_layout(&page, &retained, "generated");
}

#[test]
fn everything_else_takes_normal_layout_and_leaves_the_retained_one_alone() {
    let cases: [(&str, &[(&str, &str)]); 11] = [
        // Not expected to change, so its items were moved instead of grouped.
        ("#group{will-change:auto}", &[("group", "--x:9px")]),
        // The document, or a scroll container, may gain a scrollbar.
        (
            "#port{overflow:visible}",
            &[("group", "--x:9px;transform:translate(0,900px)")],
        ),
        ("#port{overflow:auto}", &[("group", "--x:9px")]),
        // Ink bounds and geometry of an enclosing group would change too.
        ("#port{opacity:.5}", &[("group", "--x:9px")]),
        ("#port{transform:rotate(3deg)}", &[("group", "--x:9px")]),
        ("#port{position:fixed}", &[("group", "--x:9px")]),
        // Without a motion the group does not tell its origin.
        (
            "#group{transform:scale(2)}",
            &[("group", "transform:scale(3)")],
        ),
        ("", &[("group", "--x:9px;width:90px")]),
        ("", &[("group", "transform:none")]),
        (
            "#group::before{content:'';display:block;width:var(--x);height:5px}",
            &[("group", "--x:9px")],
        ),
        ("", &[("group", "--x:9px"), ("inner", "color:red")]),
    ];
    for (extra, changes) in cases {
        let mut page = page(extra);
        let mut retained = layout_page(&page, 800., 600., &mut FixedMeasurer);
        let before = (retained.items.clone(), retained.node_bounds.clone());
        let (moved, _) = refresh(&mut page, &mut retained, changes);
        assert!(!moved, "{extra} {changes:?}");
        assert_eq!((retained.items, retained.node_bounds), before, "{extra}");
    }
}

#[test]
fn layout_after_a_move_starts_from_the_moved_boxes() {
    let mut page = page("");
    let mut retained = layout_page(&page, 800., 600., &mut FixedMeasurer);
    assert!(refresh(&mut page, &mut retained, &[("group", "--x:40px")]).0);
    let (moved, _) = refresh(&mut page, &mut retained, &[("aside", "height:50px")]);
    assert!(!moved);
    let retained = layout_page(&page, 800., 600., &mut FixedMeasurer);
    let group = retained.node_bounds[&node(&page, "group").id()];
    assert_eq!((group.x, group.y), (60., 93.));
}
