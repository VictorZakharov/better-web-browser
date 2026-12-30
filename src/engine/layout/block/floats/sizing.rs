//! Intrinsic contributions for shrink-to-fit floats, independent of flex item sizing.
use super::*;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(in crate::engine::layout) fn float_intrinsic_widths(
        &mut self,
        node: &NodeRef,
        percentage_basis: impl Into<Option<f32>>,
    ) -> (f32, f32) {
        let percentage_basis = percentage_basis.into();
        if let Some((widths, reads)) = self.intrinsic_widths.get(node.id(), percentage_basis, true)
        {
            self.replay_reads(&reads);
            return widths;
        }
        let cached = self.cached_widths(node, percentage_basis, true);
        if let crate::engine::layout::engine::width_cache::CachedWidths::Hit(widths, reads) = cached
        {
            self.replay_reads(&reads);
            self.intrinsic_widths
                .insert(node.id(), percentage_basis, true, widths, reads);
            return widths;
        }
        self.begin_reads();
        let widths = self.measure_float_widths(node, percentage_basis);
        let reads = self.end_reads();
        if let crate::engine::layout::engine::width_cache::CachedWidths::Miss(inputs) = cached {
            self.remember_widths(node, percentage_basis, true, inputs, widths, reads.clone());
        }
        self.intrinsic_widths
            .insert(node.id(), percentage_basis, true, widths, reads);
        widths
    }

    fn measure_float_widths(
        &mut self,
        node: &NodeRef,
        percentage_basis: Option<f32>,
    ) -> (f32, f32) {
        let basis = percentage_basis.unwrap_or(0.0);
        let style = self.styles.get(node);
        let margin = style.margin.resolve(basis, style.font_size).horizontal();
        let insets = style.padding.resolve(basis, style.font_size).horizontal()
            + table::resolved_table_borders(node, style, basis).horizontal();
        let resolve = |length: &Length, initial: Length| {
            resolve_outer_size(
                intrinsic_constraint(length.clone(), percentage_basis, initial),
                basis,
                style.font_size,
                insets,
                style.box_sizing,
            )
        };
        let specified = resolve(&style.width, Length::Auto).or_else(|| {
            let vertical_insets = style.padding.resolve(basis, style.font_size).vertical()
                + table::resolved_table_borders(node, style, basis).vertical();
            aspect_ratio::automatic_outer_width(
                style,
                None,
                &self.viewport,
                insets,
                vertical_insets,
            )
        });
        let (mut minimum, mut preferred) = if is_atomic_tag(node) {
            let (lo, hi) = self.atomic_float_widths(node, percentage_basis);
            // Replaced/control atoms already include their own insets and margins.
            (lo - margin, hi - margin)
        } else if let Some(width) = specified {
            (width, width)
        } else if matches!(style.display, Display::Flex | Display::InlineFlex) {
            // Atomic inline flex boxes and floats shrink to fit using the flex items'
            // intrinsic contributions, not the widest block child alone.
            (
                self.flex_container_min_content_width(node, style, percentage_basis) + insets,
                self.flex_container_intrinsic_width(node, style, percentage_basis) + insets,
            )
        } else {
            let (minimum, preferred) = self.intrinsic_content_widths(node, percentage_basis);
            (minimum + insets, preferred + insets)
        };
        if let Some(maximum) = resolve(&style.max_width, Length::Auto) {
            minimum = minimum.min(maximum);
            preferred = preferred.min(maximum);
        }
        let lower = self
            .content_minimum_width(node, style, insets)
            .or_else(|| resolve(&style.min_width, Length::Px(0.0)));
        if let Some(lower) = lower {
            minimum = minimum.max(lower);
            preferred = preferred.max(lower);
        }
        if matches!(style.display, Display::Table | Display::InlineTable) {
            // A table cannot be smaller than its grid's minimum contribution. The
            // float exclusion must reserve the same width that table layout uses.
            let table_minimum = self.intrinsic_content_widths(node, percentage_basis).0 + insets;
            minimum = minimum.max(table_minimum);
            preferred = preferred.max(table_minimum);
        }
        (minimum.max(0.0) + margin, preferred.max(0.0) + margin)
    }

    /// The border-box width of a box whose contents wrap wherever they can, whatever its own
    /// `width` says.
    pub(in crate::engine::layout) fn min_content_outer_width(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
        insets: f32,
    ) -> f32 {
        if node.tag_name() == Some("svg") {
            // Browsers let a flex item that is an inline SVG shrink to nothing.
            0.0
        } else if let Some(width) = self.natural_content_width(node, style, None) {
            width + insets
        } else if matches!(style.display, Display::Flex | Display::InlineFlex) {
            self.flex_container_min_content_width(node, style, None) + insets
        } else {
            self.intrinsic_content_widths(node, None).0 + insets
        }
    }

    fn atomic_float_widths(&mut self, node: &NodeRef, percentage_basis: Option<f32>) -> (f32, f32) {
        let mut atoms = Vec::new();
        self.collect_inline_root(
            node,
            &mut atoms,
            &mut None,
            true,
            InlineContainingBlock {
                width: percentage_basis.unwrap_or(0.0),
                height: None,
            },
        );
        self.float_inline_widths(&atoms, percentage_basis, 0.0)
    }

    pub(in crate::engine::layout) fn intrinsic_content_widths(
        &mut self,
        node: &NodeRef,
        percentage_basis: impl Into<Option<f32>>,
    ) -> (f32, f32) {
        let percentage_basis = percentage_basis.into();
        if let Some((widths, reads)) = self
            .intrinsic_widths
            .get(node.id(), percentage_basis, false)
        {
            self.replay_reads(&reads);
            return widths;
        }
        self.begin_reads();
        let basis = percentage_basis.unwrap_or(0.0);
        let style = self.styles.get(node);
        let own_context = match style.display {
            Display::Table | Display::InlineTable => Some(self.table_intrinsic_widths(node, basis)),
            Display::Grid if node.element().is_some() => {
                Some(self.grid_content_widths(node, style))
            }
            _ => None,
        };
        if let Some(widths) = own_context {
            let reads = self.end_reads();
            self.intrinsic_widths
                .insert(node.id(), percentage_basis, false, widths, reads);
            return widths;
        }
        let widths = self.flow_content_widths(node, percentage_basis);
        let reads = self.end_reads();
        self.intrinsic_widths
            .insert(node.id(), percentage_basis, false, widths, reads);
        widths
    }

    /// The content widths of a block container, with its floats beside its lines.
    fn flow_content_widths(&mut self, node: &NodeRef, percentage_basis: Option<f32>) -> (f32, f32) {
        let mut minimum = 0.0_f32;
        let mut run = FloatRun::default();
        let mut atoms = Vec::new();
        let mut space = None;
        for child in self.block_formatting_children(node) {
            let child_style = self.styles.get(&child);
            if child_style.display == Display::None
                || matches!(child_style.position, Position::Absolute | Position::Fixed)
            {
                continue;
            }
            if child.element().is_some() && child_style.float != Float::None {
                let (lo, hi) = self.float_intrinsic_widths(&child, percentage_basis);
                minimum = minimum.max(lo);
                run.float(child_style, hi);
            } else if is_block_level(child_style.display) {
                if !atoms.is_empty() {
                    let (lo, hi) = self.float_inline_widths(&atoms, percentage_basis, run.width());
                    minimum = minimum.max(lo);
                    run.line(hi);
                    atoms.clear();
                }
                space = None;
                let (lo, hi) = self.float_intrinsic_widths(&child, percentage_basis);
                minimum = minimum.max(lo);
                run.block(child_style, hi);
            } else {
                self.collect_inline_root(
                    &child,
                    &mut atoms,
                    &mut space,
                    true,
                    InlineContainingBlock {
                        width: percentage_basis.unwrap_or(0.0),
                        height: None,
                    },
                );
            }
        }
        let (lo, hi) = self.float_inline_widths(&atoms, percentage_basis, run.width());
        run.line(hi);
        (minimum.max(lo), run.widest())
    }

    /// The min-content and max-content widths of inline content whose first line stands beside
    /// floats that take `floats` of its max-content width.
    pub(in crate::engine::layout) fn float_inline_widths(
        &mut self,
        atoms: &[InlineAtom],
        basis: impl Into<Option<f32>>,
        mut floats: f32,
    ) -> (f32, f32) {
        let basis = basis.into();
        let transformed = crate::engine::layout::inline_layout::text_transform::apply(atoms);
        let atoms = transformed.as_ref();
        self.begin_inline_measurement_context();
        let mut minimum = 0.0_f32;
        let mut preferred = 0.0_f32;
        let mut run = 0.0_f32;
        let mut line = 0.0_f32;
        let mut hanging = 0.0_f32;
        for (index, atom) in atoms.iter().enumerate() {
            if matches!(atom, InlineAtom::Break) {
                minimum = minimum.max(run - hanging);
                preferred = preferred.max(floats + line - hanging);
                floats = 0.0;
                run = 0.0;
                line = 0.0;
                hanging = 0.0;
                continue;
            }
            let breaks = self.inline_break_before(atoms, index);
            let (lo, hi) = if let InlineAtom::BlockBox { node, .. } = atom {
                // Min-content uses the atomic box's minimum contribution, not its
                // shrink-to-fit size at an arbitrary measurement containing width.
                let (lo, hi) = self.float_intrinsic_widths(node, basis);
                (lo, hi)
            } else if let Some(widths) = self.replaced_intrinsic_widths(atom, basis) {
                widths
            } else {
                let measured = self.measure_atom(atom, line == 0.0, basis.unwrap_or(0.0));
                let lo = if breaks {
                    self.measure_atom(atom, true, basis.unwrap_or(0.0)).width
                } else {
                    measured.width
                };
                (lo, measured.width)
            };
            // Breaks inside words that the min-content width counts, also at the word's edges.
            let inside = self.minimum_parts(atom);
            if breaks || inside.as_ref().is_some_and(|parts| parts.starts_apart) {
                minimum = minimum.max(run - hanging);
                run = 0.0;
            }
            if let Some(parts) = inside {
                minimum = minimum.max(run + parts.first).max(parts.widest);
                run = parts.last;
            } else {
                run += lo;
            }
            line += hi;
            hanging = self.hanging_space_width(atom);
        }
        (
            minimum.max(run - hanging),
            preferred.max(floats + line - hanging),
        )
    }
}

/// Whether the node is laid out as one inline atom: a replaced element or a native control.
fn is_atomic_tag(node: &NodeRef) -> bool {
    matches!(
        node.tag_name(),
        Some("img" | "image" | "video" | "svg" | "input" | "textarea" | "select")
    )
}

fn intrinsic_constraint(length: Length, basis: Option<f32>, initial: Length) -> Length {
    // CSS Sizing 3 §5.2.1: cyclic percentages cannot inflate the ancestor whose
    // intrinsic size supplies their basis. Actual layout resolves them normally.
    if basis.is_none()
        && (matches!(length, Length::Percent(_))
            || matches!(length, Length::Calc { percent, .. } if percent != 0.0))
    {
        initial
    } else {
        length
    }
}
