use super::*;
use crate::engine::invalidation::MutationKind;
use crate::engine::layout::test_support::FixedMeasurer;

const VIEWPORT: [f32; 3] = [800.0, 600.0, 815.0];

fn retained(page: &Page) -> RetainedGeometry {
    let [width, height, style_width] = VIEWPORT;
    let output =
        layout_geometry_with_style_viewport(page, width, height, style_width, &mut FixedMeasurer);
    RetainedGeometry {
        node_bounds: output.node_bounds,
        resize_boxes: output.resize_boxes,
        scroll_boxes: output.scroll_boxes,
        fragments: output.fragments,
    }
}

/// Restyles `#probe`, or the element `target` names, and returns whether the box alone was
/// measured. Its geometry must then equal the whole page's.
fn restyle(markup: &str, target: &str, style: &str) -> bool {
    let source = Page::parse(markup, "https://example.test/");
    let mut page = source.layout_snapshot();
    let refresh = |page: &mut Page, invalidation: &RenderInvalidation| {
        page.refresh_layout_styles_after_invalidation_for_viewport(
            VIEWPORT[2],
            VIEWPORT[1],
            invalidation,
        );
    };
    refresh(
        &mut page,
        &RenderInvalidation::full(source.dom.document.id()),
    );
    let mut geometry = retained(&page);
    let node = Node::descendants(&page.dom.document)
        .find(|node| node.attr("id").as_deref() == Some(target))
        .unwrap();
    node.set_attr("style", style);
    let invalidation = RenderInvalidation {
        roots: vec![node.id()],
        impact: MutationKind::Attribute("style").impact(),
        mutation_count: 1,
        ..RenderInvalidation::default()
    };
    let detached = DetachedBox::changed_by(&page, VIEWPORT, &invalidation);
    refresh(&mut page, &invalidation);
    let measured =
        detached.is_some_and(|detached| detached.measure(&page, &mut geometry, &mut FixedMeasurer));
    if measured {
        let whole = retained(&page);
        assert_eq!(geometry.node_bounds, whole.node_bounds, "{style}");
        assert_eq!(geometry.resize_boxes, whole.resize_boxes, "{style}");
        for node in Node::descendants(&page.dom.document) {
            let id = node.id();
            assert_eq!(geometry.fragments.element(id), whole.fragments.element(id));
            assert_eq!(
                geometry.fragments.range_text(id, 0, 99),
                whole.fragments.range_text(id, 0, 99)
            );
        }
    }
    measured
}

const PAGE: &str = r#"<style>body{margin:9px} p{margin:4px} #probe{position:absolute}</style>
    <p>before</p><span id=probe style="left:5px;top:3px">Ag <b id=inner>bold</b> text</span>
    <p id=after>after</p>"#;

#[test]
fn a_restyled_probe_is_measured_alone_and_matches_a_whole_layout() {
    for style in [
        "left:-9999px;top:0;font-size:31px",
        "left:5px;top:3px;width:40px;padding:3px;border:2px solid",
        "right:10%;bottom:20px;font-size:12px;white-space:nowrap",
        "left:5px;top:3px;display:flex;transform:translateX(7px)",
        "left:50%;top:50%;margin:-8px;width:25%;height:10%",
    ] {
        assert!(restyle(PAGE, "probe", style), "{style}");
    }
    assert!(restyle(PAGE, "inner", "font-size:40px;padding:2px"));
}

#[test]
fn a_box_that_could_move_or_depend_on_other_boxes_takes_the_whole_layout() {
    for style in [
        "position:static",
        "position:relative;left:1px;top:1px",
        "display:none",
        "left:5px",
        "top:5px",
        "left:0;top:0;height:900px",
        "left:0;top:0;overflow:auto;height:5px",
    ] {
        assert!(!restyle(PAGE, "probe", style), "{style}");
    }
    assert!(!restyle(PAGE, "after", "font-size:40px"));
    for (from, to) in [
        ("body{margin:9px}", "body{position:relative}"),
        ("body{margin:9px}", "body{transform:scale(2)}"),
        ("body{margin:9px}", "[style*='31px'] + p{margin:50px}"),
        ("left:5px;top:3px", "position:static"),
        ("left:5px;top:3px", "left:5px;top:900px"),
    ] {
        let page = PAGE.replace(from, to);
        assert!(
            !restyle(&page, "probe", "left:0;top:0;font-size:31px"),
            "{to}"
        );
    }
}
