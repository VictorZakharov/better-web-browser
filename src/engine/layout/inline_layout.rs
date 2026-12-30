use super::*;
mod baseline;
pub(super) use baseline::LineFormat;
#[cfg(test)]
mod baseline_tests;
mod boundaries;
mod floats;
mod fragment_collection;
pub(super) mod geometry;
#[cfg(test)]
mod justify_tests;
mod lines;
pub(super) mod text_transform;
#[cfg(test)]
mod whitespace_tests;
mod word_breaks;
mod wrapping;
pub(super) use word_breaks::WordBreaks;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn begin_inline_measurement_context(&mut self) {
        // Inline atoms are short-lived per formatting context, so pointer-keyed measurements
        // must not outlive a context and alias recycled allocations from a later atom tree.
        self.measurement_cache.clear();
        self.inline_box_cache.clear();
    }

    pub(super) fn measure_atom<'a>(
        &mut self,
        atom: &'a InlineAtom,
        line_start: bool,
        containing_width: f32,
    ) -> MeasuredAtom<'a> {
        let containing_width = containing_width.max(0.0);
        // Only inline boxes resolve percentage sizing against the containing block. Text,
        // replaced content, and placeholders keep identical measurements across box passes.
        let containing_width_key = if matches!(
            atom,
            InlineAtom::InlineBox { .. } | InlineAtom::BlockBox { .. }
        ) {
            containing_width.to_bits()
        } else {
            0
        };
        let cache_key = (
            atom as *const InlineAtom as usize,
            line_start,
            containing_width_key,
        );
        if let Some(measured) = self.measurement_cache.get(&cache_key) {
            return measured.for_atom(atom);
        }
        let measured = match atom {
            InlineAtom::BlockBox { node, height_basis } => {
                self.measure_block_atom(atom, node, *height_basis, containing_width)
            }
            InlineAtom::Text { .. } => self.measure_text_atom(atom, line_start),
            InlineAtom::Image { width, height, .. }
            | InlineAtom::Control { width, height, .. }
            | InlineAtom::Placeholder { width, height, .. } => {
                MeasuredAtom::unbroken(atom, *width, *height)
            }
            InlineAtom::InlineBox {
                children, style, ..
            } => {
                let metrics = self.measure_inline_box(atom, children, style, containing_width);
                MeasuredAtom {
                    no_wrap: !style.white_space.wraps(),
                    ..MeasuredAtom::unbroken(atom, metrics.total_width(), metrics.total_height())
                }
            }
            // Floats take no inline space; layout_inline_atoms places them.
            InlineAtom::Float { .. } => MeasuredAtom::unbroken(atom, 0.0, 0.0),
            InlineAtom::Break => unreachable!(),
        };
        self.measurement_cache
            .insert(cache_key, CachedAtomMeasurement::from(&measured));
        measured
    }

    fn measure_block_atom<'a>(
        &mut self,
        atom: &'a InlineAtom,
        node: &NodeRef,
        height_basis: Option<f32>,
        containing_width: f32,
    ) -> MeasuredAtom<'a> {
        let (minimum, preferred) = self.float_intrinsic_widths(node, containing_width);
        let width = preferred.min(containing_width.max(minimum));
        let height = self.intrinsic_block_height(
            node,
            containing_width,
            height_basis,
            Some(UsedInlineSize {
                outer: width,
                percentage_basis: containing_width,
            }),
        );
        MeasuredAtom {
            no_wrap: Node::composed_parent(node)
                .is_some_and(|parent| !self.styles.get(&parent).white_space.wraps()),
            break_before: true,
            ..MeasuredAtom::unbroken(atom, width, height)
        }
    }

    fn measure_text_atom<'a>(
        &mut self,
        atom: &'a InlineAtom,
        line_start: bool,
    ) -> MeasuredAtom<'a> {
        let InlineAtom::Text {
            text,
            font,
            line_height,
            normal_line_height,
            no_wrap,
            preserve_space,
            ..
        } = atom
        else {
            unreachable!("only text atoms are measured as text")
        };
        let break_before = !preserve_space && text.starts_with(' ');
        let full_length = text.len();
        let text = if line_start && !preserve_space {
            text.trim_start_matches(' ')
        } else {
            text.as_str()
        };
        // Intrinsic sizing and line breaking need advances, not copied raster runs.
        // Request positioned glyphs only when inline_paint emits the final text item.
        let (width, content_height) = self.measurer.measure(text, font);
        MeasuredAtom {
            atom,
            text: Some(text),
            text_start: full_length - text.len(),
            width,
            height: if *normal_line_height {
                content_height
            } else {
                *line_height
            },
            content_height,
            no_wrap: *no_wrap,
            break_before,
        }
    }

    pub(super) fn measure_inline_box(
        &mut self,
        atom: &InlineAtom,
        children: &[InlineAtom],
        style: &ComputedStyle,
        containing_width: f32,
    ) -> InlineBoxMetrics {
        let containing_width = containing_width.max(0.0);
        let cache_key = (
            atom as *const InlineAtom as usize,
            containing_width.to_bits(),
        );
        if let Some(metrics) = self.inline_box_cache.get(&cache_key) {
            return *metrics;
        }

        let margin = style.margin.resolve(containing_width, style.font_size);
        let border = style
            .border_width
            .resolve(containing_width, style.font_size);
        let padding = style.padding.resolve(containing_width, style.font_size);
        let horizontal_insets = border.horizontal() + padding.horizontal();
        let vertical_insets = border.vertical() + padding.vertical();
        let specified_width = resolve_outer_size(
            style.width.clone(),
            containing_width,
            style.font_size,
            horizontal_insets,
            style.box_sizing,
        );
        let child_containing_width = specified_width
            .map(|width| (width - horizontal_insets).max(0.0))
            .unwrap_or(containing_width);
        let mut children_width = 0.0_f32;
        let mut children_height = 0.0_f32;
        for (index, child) in children.iter().enumerate() {
            if matches!(child, InlineAtom::Break) {
                continue;
            }
            let measured = self.measure_atom(child, index == 0, child_containing_width);
            children_width += measured.width;
            children_height = children_height.max(measured.height);
        }

        let mut border_box_width = specified_width.unwrap_or(children_width + horizontal_insets);
        let minimum = match style.min_width {
            Length::MinContent => {
                Some(self.float_inline_widths(children, None, 0.0).0 + horizontal_insets)
            }
            Length::MaxContent => {
                Some(self.float_inline_widths(children, None, 0.0).1 + horizontal_insets)
            }
            _ => resolve_outer_size(
                style.min_width.clone(),
                containing_width,
                style.font_size,
                horizontal_insets,
                style.box_sizing,
            ),
        };
        if let Some(minimum) = minimum {
            border_box_width = border_box_width.max(minimum);
        }
        if let Some(maximum) = resolve_outer_size(
            style.max_width.clone(),
            containing_width,
            style.font_size,
            horizontal_insets,
            style.box_sizing,
        ) {
            border_box_width = border_box_width.min(maximum);
        }

        let mut border_box_height = resolve_content_height(
            style.height.clone(),
            None,
            &self.viewport,
            style.font_size,
            vertical_insets,
            style.box_sizing,
        )
        .map(|height| height + vertical_insets)
        .unwrap_or(children_height + vertical_insets);
        if let Some(minimum) = resolve_content_height(
            style.min_height.clone(),
            None,
            &self.viewport,
            style.font_size,
            vertical_insets,
            style.box_sizing,
        ) {
            border_box_height = border_box_height.max(minimum + vertical_insets);
        }
        if let Some(maximum) = resolve_content_height(
            style.max_height.clone(),
            None,
            &self.viewport,
            style.font_size,
            vertical_insets,
            style.box_sizing,
        ) {
            border_box_height = border_box_height.min(maximum + vertical_insets);
        }

        let metrics = InlineBoxMetrics {
            margin,
            border,
            padding,
            border_box_width: border_box_width.max(0.0),
            border_box_height: border_box_height.max(0.0),
            children_width,
        };
        self.inline_box_cache.insert(cache_key, metrics);
        metrics
    }
}
