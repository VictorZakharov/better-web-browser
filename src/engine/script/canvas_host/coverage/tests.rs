use super::*;
use resvg::tiny_skia::{PathBuilder, PathSegment, Point, Rect};

const RULES: [FillRule; 2] = [FillRule::Winding, FillRule::EvenOdd];

fn region(width: u32, height: u32, left: i32, top: i32) -> Region {
    Region {
        width,
        height,
        left,
        top,
    }
}

/// The share of 16 by 16 points in each pixel that are inside, by an independent winding count.
fn sampled(region: &Region, path: &Path, rule: FillRule) -> Vec<f64> {
    use kurbo::Shape;
    let mut outline = kurbo::BezPath::new();
    let point = |p: Point| kurbo::Point::new(f64::from(p.x), f64::from(p.y));
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => outline.move_to(point(p)),
            PathSegment::LineTo(p) => outline.line_to(point(p)),
            PathSegment::QuadTo(a, b) => outline.quad_to(point(a), point(b)),
            PathSegment::CubicTo(a, b, c) => outline.curve_to(point(a), point(b), point(c)),
            PathSegment::Close => outline.close_path(),
        }
    }
    let mut samples = Vec::new();
    for y in 0..region.height {
        for x in 0..region.width {
            let inside = (0..16 * 16).filter(|index| {
                let at = |step: u32| (f64::from(step) + 0.5) / 16.0;
                let winding = outline.winding(kurbo::Point::new(
                    f64::from(region.left) + f64::from(x) + at(index % 16),
                    f64::from(region.top) + f64::from(y) + at(index / 16),
                ));
                match rule {
                    FillRule::Winding => winding != 0,
                    FillRule::EvenOdd => winding % 2 != 0,
                }
            });
            samples.push(inside.count() as f64 / 256.0);
        }
    }
    samples
}

fn curve(x: f32, y: f32) -> Path {
    let mut builder = PathBuilder::new();
    builder.move_to(x + 1.25, y + 3.75);
    builder.cubic_to(
        x + 18.125,
        y - 4.5,
        x + 29.25,
        y + 17.375,
        x + 6.5,
        y + 23.5,
    );
    builder.quad_to(x - 6.75, y + 11.5, x + 1.25, y + 3.75);
    builder.close();
    builder.push_circle(x + 9.25, y + 9.5, 2.125);
    builder.finish().unwrap()
}

#[test]
fn curves_holes_and_shapes_across_every_border_cover_their_area() {
    for (left, top) in [(0, 0), (-17, -11), (301, 209)] {
        let region = region(29, 25, left, top);
        for (x, y) in [(-9.5, -5.75), (0.0, 0.0), (4.25, 1.75), (17.5, 13.5)] {
            let path = curve(left as f32 + x, top as f32 + y);
            for rule in RULES {
                let actual = region.rasterize(Some(&path), rule).unwrap();
                let expected = sampled(&region, &path, rule);
                for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
                    assert!(
                        (f64::from(*actual) - expected * 255.0).abs() < 7.0,
                        "{x},{y} {rule:?} pixel {index}: {actual}, not {}",
                        expected * 255.0
                    );
                }
            }
        }
    }
}

#[test]
fn rectangles_cover_exactly_their_part_of_each_pixel() {
    let region = region(9, 6, 2, 3);
    for rect in [
        [3.25, 4.5, 5.5, 2.25],
        [2.0, 3.0, 9.0, 6.0],
        [-40.0, 4.0, 45.75, 1.0],
        [8.5, -30.0, 90.0, 34.5],
        [4.25, 5.25, 0.5, 0.5],
    ] {
        let [x, y, width, height]: [f32; 4] = rect;
        let path = PathBuilder::from_rect(Rect::from_xywh(x, y, width, height).unwrap());
        let overlap = |from: f32, size: f32, pixel: f32| {
            ((from + size).min(pixel + 1.0) - from.max(pixel)).max(0.0)
        };
        for rule in RULES {
            let actual = region.rasterize(Some(&path), rule).unwrap();
            for (index, actual) in actual.into_iter().enumerate() {
                let (column, row) = (index % 9 + 2, index / 9 + 3);
                let area = overlap(x, width, column as f32) * overlap(y, height, row as f32);
                assert_eq!(actual, (area * 255.0 + 0.5) as u8, "{rect:?} {index}");
            }
        }
    }
}

#[test]
fn windings_add_up_and_opposite_ones_leave_a_hole() {
    let region = region(12, 12, 0, 0);
    let square = |builder: &mut PathBuilder, from: f32, to: f32, reverse: bool| {
        let mut corners = [(from, from), (to, from), (to, to), (from, to)];
        if reverse {
            corners.reverse();
        }
        builder.move_to(corners[0].0, corners[0].1);
        for (x, y) in &corners[1..] {
            builder.line_to(*x, *y);
        }
        // An open contour is filled as if closed.
    };
    for (reverse, rule, center) in [
        (false, FillRule::Winding, 255),
        (true, FillRule::Winding, 0),
        (false, FillRule::EvenOdd, 0),
        (true, FillRule::EvenOdd, 0),
    ] {
        let mut builder = PathBuilder::new();
        square(&mut builder, 1.0, 11.0, false);
        square(&mut builder, 4.0, 8.0, reverse);
        let mask = region
            .rasterize(Some(&builder.finish().unwrap()), rule)
            .unwrap();
        assert_eq!([mask[0], mask[13], mask[5 * 12 + 5]], [0, 255, center]);
        assert_eq!(mask[10 * 12 + 10], 255);
    }
}

#[test]
fn overlapping_and_crossing_parts_count_once() {
    // Two half-covering bars on the same pixels, and one crossing them.
    let mut builder = PathBuilder::new();
    for _ in 0..2 {
        builder.push_rect(Rect::from_xywh(1.0, 2.5, 8.0, 0.5).unwrap());
    }
    builder.push_rect(Rect::from_xywh(4.5, 0.0, 0.5, 6.0).unwrap());
    let mask = region(10, 6, 0, 0)
        .rasterize(Some(&builder.finish().unwrap()), FillRule::Winding)
        .unwrap();
    assert_eq!([mask[22], mask[4], mask[24]], [128, 128, 191]);
    // A bow tie changes sides in the middle of its row.
    let mut builder = PathBuilder::new();
    builder.move_to(0.0, 0.0);
    builder.line_to(8.0, 9.0);
    builder.line_to(8.0, 0.0);
    builder.line_to(0.0, 9.0);
    builder.close();
    let path = builder.finish().unwrap();
    let region = region(8, 9, 0, 0);
    for rule in RULES {
        let actual = region.rasterize(Some(&path), rule).unwrap();
        for (index, (actual, expected)) in
            actual.iter().zip(sampled(&region, &path, rule)).enumerate()
        {
            let expected = expected * 255.0;
            assert!(
                (f64::from(*actual) - expected).abs() < 7.0,
                "{rule:?} pixel {index}: {actual}, not {expected}"
            );
        }
    }
}

#[test]
fn slopes_split_pixels_and_long_edges_keep_whole_rows_covered() {
    let mut builder = PathBuilder::new();
    builder.move_to(0.0, 0.0);
    builder.line_to(4.0, 0.0);
    builder.line_to(0.0, 4.0);
    let mask = region(4, 4, 0, 0)
        .rasterize(Some(&builder.finish().unwrap()), FillRule::Winding)
        .unwrap();
    for (index, sample) in mask.into_iter().enumerate() {
        let expected = match (index % 4 + index / 4).cmp(&3) {
            std::cmp::Ordering::Less => 255,
            std::cmp::Ordering::Equal => 128,
            std::cmp::Ordering::Greater => 0,
        };
        assert_eq!(sample, expected, "{index}");
    }
    // A shallow edge over thousands of cells must still sum to exactly one.
    let mut builder = PathBuilder::new();
    builder.move_to(0.3, 0.1);
    builder.line_to(4095.7, 0.9);
    builder.line_to(4095.7, 3.0);
    builder.line_to(0.3, 3.0);
    let mask = region(4096, 3, 0, 0)
        .rasterize(Some(&builder.finish().unwrap()), FillRule::Winding)
        .unwrap();
    assert!(
        mask[4096 + 1..2 * 4096 - 1]
            .iter()
            .all(|sample| *sample == 255)
    );
}

#[test]
fn empty_and_offscreen_geometry_covers_nothing() {
    let region = region(512, 512, 0, 0);
    for path in [
        None,
        Some(curve(800.0, 100.0)),
        Some(curve(100.0, 800.0)),
        Some(curve(-90.0, 100.0)),
        Some(curve(100.0, -90.0)),
    ] {
        let mask = region.rasterize(path.as_ref(), FillRule::Winding).unwrap();
        assert!(mask == vec![0; 512 * 512]);
    }
}
