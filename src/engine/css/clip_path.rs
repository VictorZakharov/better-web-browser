//! CSS basic-shape clipping with inset() and polygon(). Other shapes are not advertised.
//! https://www.w3.org/TR/css-masking-1/#the-clip-path

use super::{Edges, Length, ResolvedEdges, parse_length, scroll_spacing};
use std::sync::Arc;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum ClipPath {
    #[default]
    None,
    Inset(Edges),
    Polygon(Polygon),
}

/// Vertices are relative to the reference box; percentages use its width and height.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Polygon {
    even_odd: bool,
    points: Arc<[(Length, Length)]>,
}

/// A polygon placed over its reference box, in layout coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipOutline {
    pub even_odd: bool,
    pub points: Vec<[f32; 2]>,
}

/// Authored polygons rarely exceed a few dozen vertices; the bound keeps rasterizing cheap.
const MAX_POLYGON_POINTS: usize = 4096;

pub(crate) fn interpolate(from: &str, to: &str, progress: f64) -> Option<String> {
    if !progress.is_finite() || progress.abs() > f64::from(f32::MAX) {
        return None;
    }
    let (a, b) = match (ClipPath::parse(from)?, ClipPath::parse(to)?) {
        (ClipPath::Inset(a), ClipPath::Inset(b)) => (a, b),
        (ClipPath::Polygon(a), ClipPath::Polygon(b)) => return a.interpolate(&b, progress),
        _ => return None,
    };
    let parts = [
        (a.top, b.top),
        (a.right, b.right),
        (a.bottom, b.bottom),
        (a.left, b.left),
    ]
    .map(|(a, b)| {
        super::cssom::serialize_length(super::values::length_interpolation::blend(&a, &b, progress))
    });
    Some(format!("inset({})", parts.join(" ")))
}

impl Polygon {
    /// `polygon( <'fill-rule'>? , [<length-percentage> <length-percentage>]# )`
    /// https://drafts.csswg.org/css-shapes-1/#funcdef-basic-shape-polygon
    fn parse(inside: &str) -> Option<Self> {
        let mut vertices = super::split_css_top_level(inside, ',').peekable();
        let even_odd = match vertices.peek()?.trim() {
            "evenodd" => Some(true),
            "nonzero" => Some(false),
            _ => None,
        };
        if even_odd.is_some() {
            vertices.next();
        }
        let points = vertices
            .take(MAX_POLYGON_POINTS + 1)
            .map(|vertex| {
                let parts = scroll_spacing::split_components(vertex.trim())?;
                let [x, y] = parts.as_slice() else {
                    return None;
                };
                let coordinate =
                    |part: &str| parse_length(part).filter(|length| *length != Length::Auto);
                Some((coordinate(x)?, coordinate(y)?))
            })
            .collect::<Option<Vec<_>>>()?;
        (!points.is_empty() && points.len() <= MAX_POLYGON_POINTS).then(|| Self {
            even_odd: even_odd.unwrap_or(false),
            points: points.into(),
        })
    }

    fn map(&mut self, map: impl Fn(&Length) -> Length) {
        self.points = self.points.iter().map(|(x, y)| (map(x), map(y))).collect();
    }

    fn css_text(&self, serialize: impl Fn(&Length) -> String) -> String {
        let rule = if self.even_odd { "evenodd, " } else { "" };
        let points = self
            .points
            .iter()
            .map(|(x, y)| format!("{} {}", serialize(x), serialize(y)))
            .collect::<Vec<_>>()
            .join(", ");
        format!("polygon({rule}{points})")
    }

    /// Polygons interpolate vertex by vertex when their rules and vertex counts match.
    fn interpolate(&self, to: &Self, progress: f64) -> Option<String> {
        if self.even_odd != to.even_odd || self.points.len() != to.points.len() {
            return None;
        }
        let blend = super::values::length_interpolation::blend;
        let points = self
            .points
            .iter()
            .zip(to.points.iter())
            .map(|(a, b)| (blend(&a.0, &b.0, progress), blend(&a.1, &b.1, progress)))
            .collect();
        let between = Self {
            even_odd: self.even_odd,
            points,
        };
        Some(between.css_text(|length| super::cssom::serialize_length(length.clone())))
    }
}

impl ClipPath {
    /// Whether opposite insets meet, leaving no area whatever the reference box.
    pub(crate) fn is_empty_area(&self) -> bool {
        let meet = |start: &Length, end: &Length| {
            matches!((start, end),
            (Length::Percent(start), Length::Percent(end)) if start + end >= 100.0)
        };
        matches!(self, Self::Inset(edges)
            if meet(&edges.top, &edges.bottom) || meet(&edges.left, &edges.right))
    }
    pub(crate) fn apply_zoom(&mut self, scale: f32) {
        match self {
            Self::None => {}
            Self::Inset(edges) => *edges = super::values::zoom::edges(edges, scale),
            Self::Polygon(polygon) => {
                polygon.map(|length| super::values::zoom::length(length, scale));
            }
        }
    }
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let value = value.trim().to_ascii_lowercase();
        if value == "none" {
            return Some(Self::None);
        }
        if let Some(inside) = value
            .strip_prefix("polygon(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            return Polygon::parse(inside).map(Self::Polygon);
        }
        let inside = value.strip_prefix("inset(")?.strip_suffix(')')?;
        let parts = scroll_spacing::split_components(inside)?;
        if !(1..=4).contains(&parts.len()) {
            return None;
        }
        let lengths = parts
            .iter()
            .map(|part| parse_length(part).filter(|length| *length != Length::Auto))
            .collect::<Option<Vec<_>>>()?;
        Some(Self::Inset(scroll_spacing::expand_edges(&lengths)))
    }

    pub(crate) fn resolve_relative_units(
        &mut self,
        viewport_width: f32,
        viewport_height: f32,
        root_font_size: f32,
    ) {
        match self {
            Self::None => {}
            Self::Inset(edges) => {
                *edges = edges.clone().resolve_relative_units(
                    viewport_width,
                    viewport_height,
                    root_font_size,
                );
            }
            Self::Polygon(polygon) => polygon.map(|length| {
                length
                    .clone()
                    .resolve_root_font_units(root_font_size)
                    .resolve_viewport_units(viewport_width, viewport_height)
            }),
        }
    }

    /// The clipping polygon over a reference box, or `None` for any other clip.
    pub(crate) fn outline(
        &self,
        [x, y, width, height]: [f32; 4],
        font_size: f32,
    ) -> Option<ClipOutline> {
        let Self::Polygon(polygon) = self else {
            return None;
        };
        let points = polygon
            .points
            .iter()
            .map(|(left, top)| {
                Some([
                    x + left.resolve(width, font_size)?,
                    y + top.resolve(height, font_size)?,
                ])
            })
            .collect::<Option<Vec<_>>>()?;
        Some(ClipOutline {
            even_odd: polygon.even_odd,
            points,
        })
    }

    pub(crate) fn inset(self, width: f32, height: f32, font_size: f32) -> Option<ResolvedEdges> {
        let Self::Inset(edges) = self else {
            return None;
        };
        Some(ResolvedEdges {
            top: edges.top.resolve(height, font_size)?,
            right: edges.right.resolve(width, font_size)?,
            bottom: edges.bottom.resolve(height, font_size)?,
            left: edges.left.resolve(width, font_size)?,
        })
    }

    pub(crate) fn serialize(self, font_size: f32) -> String {
        let edges = match self {
            Self::None => return "none".into(),
            Self::Polygon(polygon) => {
                return polygon.css_text(|length| {
                    super::cssom::serialize_scroll_spacing(length.clone(), font_size)
                });
            }
            Self::Inset(edges) => edges,
        };
        let parts = [edges.top, edges.right, edges.bottom, edges.left]
            .map(|length| super::cssom::serialize_scroll_spacing(length, font_size));
        format!("inset({})", parts.join(" "))
    }

    pub(crate) fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{css::StyleSet, dom};

    #[test]
    fn inset_interpolation_keeps_negative_percentage_edges_and_real_box_bases() {
        let value = interpolate(
            "inset(-50% -10% -50% -50%)",
            "inset(-50% 150% -50% -50%)",
            0.25,
        )
        .unwrap();
        let clip = ClipPath::parse(&value)
            .unwrap()
            .inset(200.0, 100.0, 16.0)
            .unwrap();
        assert_eq!(
            (clip.top, clip.right, clip.bottom, clip.left),
            (-50.0, 60.0, -50.0, -100.0)
        );
        assert!(interpolate("none", "inset(0)", 0.5).is_none());
        assert!(interpolate("circle(40%)", "circle(10%)", 0.5).is_none());
        assert!(interpolate("inset(0)", "inset(20%)", f64::NAN).is_none());
    }

    #[test]
    fn inset_shorthand_parses_units_and_rejects_unsupported_shapes() {
        let clip = ClipPath::parse("inset(10% calc(1px + 2px) 4px)").unwrap();
        let offsets = clip.inset(100.0, 200.0, 16.0).unwrap();
        assert_eq!(
            (offsets.top, offsets.right, offsets.bottom, offsets.left),
            (20.0, 3.0, 4.0, 3.0)
        );
        assert!(ClipPath::parse("circle(40%)").is_none());
        assert!(ClipPath::parse("inset(10% round 5px)").is_none());
        assert!(ClipPath::parse("inset(auto)").is_none());
    }

    #[test]
    fn polygons_resolve_against_their_box_and_interpolate_by_vertex() {
        let clip =
            ClipPath::parse("polygon(evenodd, 9px 0, calc(100% - 9px) 0, 50% 100%)").unwrap();
        let outline = clip.outline([10.0, 20.0, 100.0, 50.0], 16.0).unwrap();
        assert!(outline.even_odd);
        assert_eq!(outline.points, [[19.0, 20.0], [101.0, 20.0], [60.0, 70.0]]);
        for invalid in [
            "polygon()",
            "polygon(1px)",
            "polygon(1px 2px,)",
            "polygon(auto 0)",
        ] {
            assert!(ClipPath::parse(invalid).is_none(), "{invalid}");
        }
        let middle = interpolate("polygon(0 0, 100% 0)", "polygon(20px 0, 50% 10px)", 0.5).unwrap();
        let outline = ClipPath::parse(&middle)
            .unwrap()
            .outline([0.0, 0.0, 100.0, 100.0], 16.0)
            .unwrap();
        assert_eq!(outline.points, [[10.0, 0.0], [75.0, 5.0]]);
        assert!(interpolate("polygon(0 0)", "polygon(0 0, 1px 1px)", 0.5).is_none());
        assert!(interpolate("polygon(0 0)", "inset(0)", 0.5).is_none());
    }

    #[test]
    fn clip_path_is_non_inherited_and_css_wide_keywords_resolve() {
        let dom = dom::parse(
            "<style>html{font-size:10px}div{clip-path:inset(1rem 10%)}span{clip-path:inherit}</style><div><span>x</span><b>y</b></div>",
        );
        let styles = StyleSet::from_dom(&dom, &[], 800.0);
        let parent = dom.elements_named("div").next().unwrap();
        let inherited = dom.elements_named("span").next().unwrap();
        let initial = dom.elements_named("b").next().unwrap();
        let expected = ClipPath::parse("inset(10px 10%)").unwrap();
        assert_eq!(styles.get(&parent).clip_path, expected);
        assert_eq!(styles.get(&inherited).clip_path, expected);
        assert_eq!(styles.get(&initial).clip_path, ClipPath::None);
    }
}
