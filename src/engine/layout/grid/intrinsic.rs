//! A grid container's own min-content and max-content widths: its columns sized under the
//! corresponding constraint, plus gutters.
//! https://www.w3.org/TR/css-grid-1/#intrinsic-sizes
use super::*;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(in crate::engine::layout) fn grid_content_widths(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
    ) -> (f32, f32) {
        let GridStructure {
            mut column_tracks,
            column_gap,
            placements,
            ..
        } = self.grid_structure(node, style, 0.0, None);
        // A percentage of the width being computed is cyclic and sizes to its content.
        // https://www.w3.org/TR/css-grid-1/#valdef-grid-template-columns-length-percentage-0
        for track in &mut column_tracks {
            if matches!(track, GridTrack::Fixed(length) if length.has_percentage()) {
                *track = GridTrack::Auto;
            }
        }
        let sizes = self.content_sized_tracks(
            &column_tracks,
            &placements,
            0.0,
            column_gap,
            style.font_size,
        );
        let gutters = column_gap * column_tracks.len().saturating_sub(1) as f32;
        let minimum = sizes.iter().map(|size| size.base).sum::<f32>();
        let maximum = sizes
            .iter()
            .filter(|size| size.flex == 0.0)
            .map(|size| size.limit.max(size.base))
            .sum::<f32>();
        // The fr size is the largest that any flexible column's content asks for.
        // https://www.w3.org/TR/css-grid-1/#algo-flex-tracks
        let mut fraction = sizes
            .iter()
            .filter(|size| size.flex > 0.0)
            .map(|size| size.base / size.flex.max(1.0))
            .fold(0.0, f32::max);
        for item in &placements {
            let range = item.column..item.column_end;
            let flex: f32 = sizes[range.clone()].iter().map(|size| size.flex).sum();
            if flex == 0.0 {
                continue;
            }
            let rigid: f32 = sizes[range.clone()]
                .iter()
                .filter(|size| size.flex == 0.0)
                .map(|size| size.limit.max(size.base))
                .sum();
            let spanned_gutters = column_gap * range.len().saturating_sub(1) as f32;
            let content = self.float_intrinsic_widths(&item.node, None).1;
            fraction = fraction.max((content - rigid - spanned_gutters) / flex.max(1.0));
        }
        let flexible: f32 = sizes.iter().map(|size| size.flex * fraction).sum();
        (minimum + gutters, minimum.max(maximum + flexible) + gutters)
    }
}
