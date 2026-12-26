//! Grid templates, automatic tracks, placement and gaps.

use super::values::grid_auto::{GridAutoFlow, tracks_valid};
use super::*;

fn is_line(candidate: &Candidate<'_>) -> bool {
    GridLine::parse(candidate.value).is_some()
}

fn is_gap(candidate: &Candidate<'_>) -> bool {
    parse_length(candidate.value).is_some()
}

/// Named-line placement and fit-content clamping remain unsupported, and accepting a template
/// does not claim them. Line names are valid declarations, and layout already ignores them; only
/// the feature query declines them while named-line placement is unsupported.
fn is_template(candidate: &Candidate<'_>) -> bool {
    (candidate.keep_incomplete || !candidate.value.contains('['))
        && parse_grid_track_list(candidate.value).is_some()
}

fn is_subgrid(name: &str, value: &str) -> bool {
    name == "grid-template-rows" && value.trim().eq_ignore_ascii_case("subgrid")
}

pub(super) const PROPERTIES: &[Property] = &[
    Property::new(&["grid-template-columns", "-ms-grid-columns"])
        .apply(|style, v| {
            if parse_grid_track_list(v.value).is_some() {
                style.grid_template_columns = v.value.to_string();
            }
        })
        .copy(|style, source, _| {
            let columns = &source.grid_template_columns;
            style.grid_template_columns.clone_from(columns);
        })
        .accepts(is_template),
    Property::new(&["grid-template-rows", "-ms-grid-rows"])
        .apply(|style, v| {
            if parse_grid_track_list(v.value).is_some() || is_subgrid(v.name, v.value) {
                style.grid_template_rows = v.value.to_string();
            }
        })
        .copy(|style, source, _| {
            let rows = &source.grid_template_rows;
            style.grid_template_rows.clone_from(rows);
        })
        .accepts(|v| is_subgrid(v.name, v.value) || is_template(v)),
    Property::new(&["grid-template-areas"])
        .apply(|style, v| style.grid_template_areas = v.value.to_string())
        .copy(|style, source, _| {
            let areas = &source.grid_template_areas;
            style.grid_template_areas.clone_from(areas);
        }),
    Property::new(&["grid-template"])
        .apply(|style, v| assign_grid_template(style, v.value))
        .copy(|style, source, _| {
            let columns = &source.grid_template_columns;
            style.grid_template_columns.clone_from(columns);
            let rows = &source.grid_template_rows;
            style.grid_template_rows.clone_from(rows);
            let areas = &source.grid_template_areas;
            style.grid_template_areas.clone_from(areas);
        }),
    Property::new(&["grid-auto-columns"])
        .apply(|style, v| {
            if tracks_valid(v.value) {
                style.grid_auto_columns = v.value.into();
            }
        })
        .copy(|style, source, _| {
            style
                .grid_auto_columns
                .clone_from(&source.grid_auto_columns)
        })
        .css_text(|style, _| style.grid_auto_columns.clone())
        .accepts(|v| tracks_valid(v.value)),
    Property::new(&["grid-auto-rows"])
        .apply(|style, v| {
            if tracks_valid(v.value) {
                style.grid_auto_rows = v.value.into();
            }
        })
        .copy(|style, source, _| style.grid_auto_rows.clone_from(&source.grid_auto_rows))
        .css_text(|style, _| style.grid_auto_rows.clone())
        .accepts(|v| tracks_valid(v.value)),
    Property::new(&["grid-auto-flow"])
        .apply(|style, v| set(&mut style.grid_auto_flow, GridAutoFlow::parse(v.value)))
        .copy(|style, source, _| style.grid_auto_flow = source.grid_auto_flow)
        .css_text(|style, _| style.grid_auto_flow.css_text().into())
        .accepts(|v| GridAutoFlow::parse(v.value).is_some()),
    Property::new(&["column-gap", "grid-column-gap"])
        .apply(|style, v| assign_length(&mut style.grid_column_gap, v.value))
        .copy(|style, source, _| style.grid_column_gap = source.grid_column_gap.clone())
        .accepts(is_gap),
    Property::new(&["row-gap", "grid-row-gap"])
        .apply(|style, v| assign_length(&mut style.grid_row_gap, v.value))
        .copy(|style, source, _| style.grid_row_gap = source.grid_row_gap.clone())
        .accepts(is_gap),
    Property::new(&["gap", "grid-gap"])
        .apply(|style, v| assign_grid_gap(style, v.value))
        .copy(|style, source, _| {
            style.grid_column_gap = source.grid_column_gap.clone();
            style.grid_row_gap = source.grid_row_gap.clone();
        }),
    Property::new(&["grid-column-start"])
        .apply(|style, v| set(&mut style.grid_column_start, GridLine::parse(v.value)))
        .copy(|style, source, _| style.grid_column_start = source.grid_column_start)
        .css_text(|style, _| style.grid_column_start.css_text())
        .accepts(is_line),
    Property::new(&["-ms-grid-column"])
        .apply(|style, v| set(&mut style.grid_column_start, GridLine::parse(v.value)))
        .copy(|style, source, _| style.grid_column_start = source.grid_column_start),
    Property::new(&["grid-column-end"])
        .apply(|style, v| set(&mut style.grid_column_end, GridLine::parse(v.value)))
        .copy(|style, source, _| style.grid_column_end = source.grid_column_end)
        .css_text(|style, _| style.grid_column_end.css_text())
        .accepts(is_line),
    Property::new(&["grid-row-start"])
        .apply(|style, v| set(&mut style.grid_row_start, GridLine::parse(v.value)))
        .copy(|style, source, _| style.grid_row_start = source.grid_row_start)
        .css_text(|style, _| style.grid_row_start.css_text())
        .accepts(is_line),
    Property::new(&["-ms-grid-row"])
        .apply(|style, v| set(&mut style.grid_row_start, GridLine::parse(v.value)))
        .copy(|style, source, _| style.grid_row_start = source.grid_row_start),
    Property::new(&["grid-row-end"])
        .apply(|style, v| set(&mut style.grid_row_end, GridLine::parse(v.value)))
        .copy(|style, source, _| style.grid_row_end = source.grid_row_end)
        .css_text(|style, _| style.grid_row_end.css_text())
        .accepts(is_line),
    Property::new(&["grid-column"])
        .apply(|style, v| {
            let (start, end) = (&mut style.grid_column_start, &mut style.grid_column_end);
            assign_grid_axis(start, end, v.value);
        })
        .copy(|style, source, _| {
            style.grid_column_start = source.grid_column_start;
            style.grid_column_end = source.grid_column_end;
        }),
    Property::new(&["grid-row"])
        .apply(|style, v| {
            let (start, end) = (&mut style.grid_row_start, &mut style.grid_row_end);
            assign_grid_axis(start, end, v.value);
        })
        .copy(|style, source, _| {
            style.grid_row_start = source.grid_row_start;
            style.grid_row_end = source.grid_row_end;
        }),
    Property::new(&["grid-area"])
        .apply(|style, v| assign_grid_area(style, v.value))
        .copy(|style, source, _| {
            style.grid_area_name.clone_from(&source.grid_area_name);
            style.grid_column_start = source.grid_column_start;
            style.grid_column_end = source.grid_column_end;
            style.grid_row_start = source.grid_row_start;
            style.grid_row_end = source.grid_row_end;
        }),
];
