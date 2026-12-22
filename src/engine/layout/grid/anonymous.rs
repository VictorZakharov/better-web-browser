//! Contiguous text inside a grid container forms an anonymous grid item.
//! https://drafts.csswg.org/css-grid-1/#grid-items
//
// The run's first text node stands for the anonymous box: it is a non-element whose computed
// style only inherits, which is the style an anonymous box has.
use super::*;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// The nodes of the anonymous item `leader` stands for, or `None` for an element.
    pub(in crate::engine::layout) fn anonymous_run(
        &self,
        leader: &NodeRef,
    ) -> Option<Vec<NodeRef>> {
        if leader.element().is_some() {
            return None;
        }
        let siblings = Node::composed_parent(leader)
            .map_or_else(Vec::new, |parent| self.box_children(&parent));
        let run = siblings
            .into_iter()
            .skip_while(|node| node.id() != leader.id())
            .take_while(|node| node.element().is_none())
            .collect::<Vec<_>>();
        Some(if run.is_empty() {
            vec![leader.clone()]
        } else {
            run
        })
    }

    /// Element children and one leader per text run. A run of only collapsible white space
    /// generates no box, even when `white-space` would preserve it.
    pub(super) fn grid_item_nodes(&self, node: &NodeRef) -> Vec<NodeRef> {
        let mut items: Vec<NodeRef> = Vec::new();
        let mut leader: Option<NodeRef> = None;
        let mut rendered = false;
        for child in self.box_children(node) {
            if child.element().is_some() {
                items.extend(leader.take().filter(|_| rendered));
                rendered = false;
                items.push(child);
            } else if let NodeData::Text(text) | NodeData::Cdata(text) = &child.data {
                rendered |= flex::has_rendered_text(&text.borrow());
                leader.get_or_insert(child.clone());
            }
        }
        items.extend(leader.filter(|_| rendered));
        items
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::layout::test_support::FixedMeasurer;
    use crate::engine::layout::*;

    fn text_rects(html: &str) -> Vec<(String, RectF)> {
        let page = Page::parse(html, "https://example.test/");
        let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
        output
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text { text, rect, .. } if !text.trim().is_empty() => {
                    Some((text.to_string(), *rect))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn direct_text_is_a_grid_item_that_aligns_and_takes_a_cell() {
        let texts = text_rects(
            "<style>body{margin:0}main{display:grid;width:400px;height:100px;\
             grid-template-columns:200px 200px;align-items:center}</style>\
             <main>Alpha<i>Beta</i></main>",
        );
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert_eq!(texts[0].0, "Alpha");
        assert_eq!(texts[0].1.x, 0.0);
        assert_eq!(texts[1].1.x, 200.0);
        assert_eq!(texts[0].1.y, texts[1].1.y);
        assert!(texts[0].1.y > 30.0, "{texts:?}");
    }

    #[test]
    fn a_shrink_to_fit_grid_is_as_wide_as_its_text() {
        let page = Page::parse(
            "<style>body{margin:0}main{display:flex}a{display:grid}</style>\
             <main><a>Hello there</a><b>x</b></main>",
            "https://example.test/",
        );
        let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
        let width = |tag| {
            let node = page.dom.elements_named(tag).next().unwrap();
            output.node_bounds[&node.id()].width
        };
        assert!(
            width("a") > 5.0 * width("b"),
            "{} {}",
            width("a"),
            width("b")
        );
    }

    #[test]
    fn adjacent_text_nodes_share_one_item_and_white_space_makes_none() {
        let texts = text_rects(
            "<style>body{margin:0}main{display:grid;width:400px;\
             grid-template-columns:100px 100px 100px}</style>\
             <main> <i>a</i> <i>b</i> one<!-- -->two </main>",
        );
        let x = |label: &str| {
            texts
                .iter()
                .find(|(text, _)| text.contains(label))
                .unwrap()
                .1
        };
        assert_eq!((x("a").x, x("b").x, x("one").x), (0.0, 100.0, 200.0));
        assert_eq!(x("one").y, x("two").y);
    }
}
