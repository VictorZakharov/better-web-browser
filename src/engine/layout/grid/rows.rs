//! Resolve spanning contributions after the non-spanning intrinsic row sizes.
//! https://www.w3.org/TR/css-grid-1/#algo-spanning-items
use super::*;

pub(super) fn is_fixed(track: Option<&GridTrack>) -> bool {
    matches!(track, Some(GridTrack::Fixed(_)))
}

pub(super) fn has_fixed_minimum(track: Option<&GridTrack>) -> bool {
    matches!(track, Some(GridTrack::MinMax(minimum, _)) if matches!(**minimum, GridTrack::Fixed(_)))
}

fn fraction(track: Option<&GridTrack>) -> f32 {
    match track {
        Some(GridTrack::Fraction(value)) => *value,
        Some(GridTrack::MinMax(_, maximum)) => fraction(Some(maximum)),
        _ => 0.0,
    }
}

pub(super) fn resolve(
    tracks: &[GridTrack],
    heights: &mut [f32],
    contributions: &[(usize, usize, f32)],
    gap: f32,
    available: Option<f32>,
    stretch: bool,
) {
    let mut spans = contributions.to_vec();
    spans.sort_by_key(|&(start, end, _)| end - start);
    grow_spanned_rows(tracks, heights, &spans, gap);
    if let Some(available) = available {
        if stretch && !(0..heights.len()).any(|i| fraction(tracks.get(i)) > 0.0) {
            stretch_automatic_rows(tracks, heights, gap, available);
        } else {
            fill_flexible_rows(tracks, heights, gap, available);
        }
        return;
    }
    let flex_size = content_flex_size(tracks, heights, &spans, gap);
    for (i, height) in heights.iter_mut().enumerate() {
        let factor = fraction(tracks.get(i));
        if factor > 0.0 {
            *height = height.max(factor * flex_size);
        }
    }
}

fn grow_spanned_rows(
    tracks: &[GridTrack],
    heights: &mut [f32],
    spans: &[(usize, usize, f32)],
    gap: f32,
) {
    for &(start, end, height) in spans {
        if end - start <= 1 || (start..end).any(|i| fraction(tracks.get(i)) > 0.0) {
            continue;
        }
        let extra =
            (height - heights[start..end].iter().sum::<f32>() - gap * (end - start - 1) as f32)
                .max(0.0);
        let growable = (start..end)
            .filter(|&i| !is_fixed(tracks.get(i)))
            .collect::<Vec<_>>();
        for &i in &growable {
            heights[i] += extra / growable.len() as f32;
        }
    }
}

/// The height of one `fr` in a grid without a definite height, which retains its content.
/// Spanning items crossing flexible tracks contribute to it, not to the min-content headings
/// alongside those tracks.
fn content_flex_size(
    tracks: &[GridTrack],
    heights: &[f32],
    spans: &[(usize, usize, f32)],
    gap: f32,
) -> f32 {
    let mut flex_size = 0.0_f32;
    for (i, &height) in heights.iter().enumerate() {
        let factor = fraction(tracks.get(i));
        if factor > 0.0 {
            flex_size = flex_size.max(height / factor.max(1.0));
        }
    }
    for &(start, end, height) in spans {
        let factors: f32 = (start..end).map(|i| fraction(tracks.get(i))).sum();
        if factors == 0.0 {
            continue;
        }
        let nonflex: f32 = (start..end)
            .filter(|&i| fraction(tracks.get(i)) == 0.0)
            .map(|i| heights[i])
            .sum();
        flex_size =
            flex_size.max((height - nonflex - gap * (end - start - 1) as f32) / factors.max(1.0));
    }
    flex_size
}

/// CSS Grid §12.7: a definite container's flex fraction is determined by
/// its remaining space, not by unbounded max-content contributions.
fn fill_flexible_rows(tracks: &[GridTrack], heights: &mut [f32], gap: f32, available: f32) {
    let nonflex: f32 = heights
        .iter()
        .enumerate()
        .filter(|(i, _)| fraction(tracks.get(*i)) == 0.0)
        .map(|(_, h)| h)
        .sum();
    let mut free = available - nonflex - gap * heights.len().saturating_sub(1) as f32;
    let mut pending = (0..heights.len())
        .filter(|&i| fraction(tracks.get(i)) > 0.0)
        .collect::<Vec<_>>();
    loop {
        let factors: f32 = pending.iter().map(|&i| fraction(tracks.get(i))).sum();
        let unit = free.max(0.0) / factors.max(1.0);
        let mut froze = false;
        pending.retain(|&i| {
            if heights[i] > fraction(tracks.get(i)) * unit {
                free -= heights[i];
                froze = true;
                false
            } else {
                true
            }
        });
        if !froze {
            for i in pending {
                heights[i] = fraction(tracks.get(i)) * unit;
            }
            break;
        }
    }
}

/// Rows with an automatic maximum share the leftover space equally.
/// https://drafts.csswg.org/css-grid-1/#algo-stretch
fn stretch_automatic_rows(tracks: &[GridTrack], heights: &mut [f32], gap: f32, available: f32) {
    let automatic = |index: usize| {
        let track = tracks.get(index);
        match track {
            Some(GridTrack::MinMax(_, maximum)) => matches!(**maximum, GridTrack::Auto),
            Some(track) => matches!(track, GridTrack::Auto),
            None => true,
        }
    };
    let count = (0..heights.len()).filter(|&index| automatic(index)).count();
    let used = heights.iter().sum::<f32>() + gap * heights.len().saturating_sub(1) as f32;
    let free = available - used;
    if count == 0 || free <= 0.0 {
        return;
    }
    for (index, height) in heights.iter_mut().enumerate() {
        if automatic(index) {
            *height += free / count as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spanning_sidebar_does_not_expand_intrinsic_title_rows() {
        let page = Page::parse(
            r#"<style>body{margin:0}
          main{display:grid;width:600px;grid-template-columns:400px 200px;
            grid-template-rows:min-content min-content 1fr;row-gap:10px;
            grid-template-areas:'title rail' 'tabs rail' 'body rail'}
          h1{grid-area:title;height:40px;margin:0} nav{grid-area:tabs;height:30px}
          article{grid-area:body;height:100px} aside{grid-area:rail;height:600px}
        </style><main><h1>Title</h1><nav>Tabs</nav><article>Body</article><aside>Rail</aside></main>"#,
            "https://example.test/",
        );
        let output = layout_page(
            &page,
            800.0,
            600.0,
            &mut crate::engine::layout::test_support::FixedMeasurer,
        );
        let bounds = |tag| output.node_bounds[&page.dom.elements_named(tag).next().unwrap().id()];
        assert_eq!(bounds("nav").y, 50.0);
        assert_eq!(bounds("article").y, 90.0);
        assert_eq!(bounds("main").height, 600.0);
    }

    #[test]
    fn automatic_rows_stretch_into_a_definite_container_only() {
        let tracks = [
            GridTrack::Auto,
            GridTrack::Fixed(Length::Px(20.0)),
            GridTrack::Auto,
        ];
        let resolved = |available, stretch| {
            let mut sizes = [10.0, 20.0, 30.0];
            resolve(&tracks, &mut sizes, &[], 5.0, available, stretch);
            sizes
        };
        assert_eq!(resolved(Some(110.0), true), [30.0, 20.0, 50.0]);
        assert_eq!(resolved(Some(110.0), false), [10.0, 20.0, 30.0]);
        assert_eq!(resolved(Some(40.0), true), [10.0, 20.0, 30.0]);
        assert_eq!(resolved(None, true), [10.0, 20.0, 30.0]);
    }

    #[test]
    fn intrinsic_spans_respect_fixed_rows_and_flex_ratios() {
        let mut sizes = [20.0, 10.0, 0.0];
        resolve(
            &[
                GridTrack::Fixed(Length::Px(20.0)),
                GridTrack::Auto,
                GridTrack::Auto,
            ],
            &mut sizes,
            &[(0, 3, 100.0)],
            5.0,
            None,
            true,
        );
        assert_eq!(sizes, [20.0, 40.0, 30.0]);
        let mut sizes = [30.0, 0.0, 0.0];
        resolve(
            &[
                GridTrack::Auto,
                GridTrack::Fraction(2.0),
                GridTrack::Fraction(1.0),
            ],
            &mut sizes,
            &[(0, 3, 180.0)],
            0.0,
            None,
            true,
        );
        assert_eq!(sizes, [30.0, 100.0, 50.0]);
    }

    #[test]
    fn stretched_grid_items_publish_resolved_boxes_and_percentage_descendants() {
        let page = Page::parse(
            r#"<style>body{margin:0} main{display:grid;width:400px;grid-template-columns:200px 200px;
              grid-template-rows:min-content 1fr;grid-template-areas:'title rail' 'body rail'}
              h1{grid-area:title;height:40px;margin:0} article{grid-area:body;padding:5px;overflow:hidden}
              aside{grid-area:rail;height:200px} div{height:50%;background:red}
            </style><main><h1>Title</h1><article><div></div></article><aside>Rail</aside></main>"#,
            "https://example.test/",
        );
        let output = layout_page(
            &page,
            800.0,
            600.0,
            &mut crate::engine::layout::test_support::FixedMeasurer,
        );
        let bounds = |tag| output.node_bounds[&page.dom.elements_named(tag).next().unwrap().id()];
        assert_eq!(bounds("article").height, 160.0);
        assert_eq!(bounds("div").height, 75.0);
        assert_eq!(bounds("div").y, 45.0);
        assert!(output.items.iter().any(|item| matches!(item,
            DisplayItem::BeginClip { bounds } if bounds.height == 160.0)));
        let article = page.dom.elements_named("article").next().unwrap().id();
        assert_eq!(
            output
                .node_paint_order
                .iter()
                .filter(|id| **id == article)
                .count(),
            1
        );
    }
}
