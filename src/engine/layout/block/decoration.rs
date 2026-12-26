use super::super::*;

pub(super) struct BlockDecoration {
    border_index: Option<usize>,
    background_index: Option<usize>,
    background_image_indexes: Vec<usize>,
    shadow_indexes: Vec<(usize, usize)>,
    borders: ResolvedEdges,
}
impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn begin_block_decoration(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
        borders: ResolvedEdges,
        rect: RectF,
    ) -> BlockDecoration {
        if self.emit_paint {
            self.push_decoration_boundary(true, (!node.is_generated_pseudo()).then_some(node.id()));
        }
        let mut shadow_indexes = self.reserve_shadows(style, rect, false);
        // The canvas already paints a propagated root or body background.
        let own_background =
            self.emit_paint && style.visibility && !self.paints_canvas_background(node);
        let mut background_index = None;
        let mut background_image_indexes = Vec::new();
        if own_background {
            if style.background_color.alpha > 0 {
                background_index = Some(self.reserve_background_color(style, rect));
            }
            background_image_indexes = self.reserve_background_images(style, rect);
        }
        shadow_indexes.extend(self.reserve_shadows(style, rect, true));
        let border_index = self.reserve_border(style, rect, borders);
        if self.emit_paint {
            self.push_decoration_boundary(false, None);
        }
        BlockDecoration {
            border_index,
            background_index,
            background_image_indexes,
            shadow_indexes,
            borders,
        }
    }

    fn push_decoration_boundary(&mut self, entering: bool, node_id: Option<NodeId>) {
        self.output.items.push(DisplayItem::PaintBoundary {
            kind: super::paint_order::DECORATION,
            entering,
            level: 0,
            isolates: false,
            node_id,
        });
    }

    fn reserve_background_color(&mut self, style: &ComputedStyle, rect: RectF) -> usize {
        let index = self.output.items.len();
        self.output.items.push(DisplayItem::SolidRect {
            rect: RectF {
                height: 0.0,
                ..rect
            },
            color: style.background_color,
            radius: 0.0,
        });
        index
    }

    /// Reserves one slot per layer until the auto block height is known.
    fn reserve_background_images(&mut self, style: &ComputedStyle, rect: RectF) -> Vec<usize> {
        let mut indexes = Vec::new();
        // First specified image is nearest the user; color is below every layer.
        for image in style.background_image.0.iter().rev() {
            if matches!(image, ImageSource::None) {
                continue;
            }
            indexes.push(self.output.items.len());
            self.output.items.push(DisplayItem::SolidRect {
                rect,
                color: Color::TRANSPARENT,
                radius: 0.0,
            });
        }
        indexes
    }

    fn reserve_border(
        &mut self,
        style: &ComputedStyle,
        rect: RectF,
        borders: ResolvedEdges,
    ) -> Option<usize> {
        let painted = self.emit_paint
            && style.visibility
            && style.resolved_border_colors().iter().any(|c| c.alpha > 0)
            && (borders.vertical() > 0.0 || borders.horizontal() > 0.0);
        painted.then(|| {
            let index = self.output.items.len();
            self.output.items.push(DisplayItem::BorderRect {
                rect,
                widths: [borders.top, borders.right, borders.bottom, borders.left],
                colors: style.resolved_border_colors(),
                radius: 0.0,
            });
            index
        })
    }

    pub(super) fn finish_block_decoration(
        &mut self,
        style: &ComputedStyle,
        rect: RectF,
        decoration: BlockDecoration,
    ) -> f32 {
        let BlockDecoration {
            border_index,
            background_index,
            background_image_indexes,
            shadow_indexes,
            borders,
        } = decoration;
        let radius = resolve_border_radius(style.border_radius.clone(), rect, style.font_size);
        for (at, index) in shadow_indexes {
            if let Some(item) =
                super::super::background::shadows::paint_item(style, index, rect, radius, borders)
            {
                self.output.items[at] = item;
            }
        }
        for index in [border_index, background_index].into_iter().flatten() {
            settle_rect(&mut self.output.items[index], rect, radius);
        }
        self.paint_background_images(style, background_image_indexes, rect, radius);
        radius
    }

    /// Paints each background layer into the slot reserved for it.
    fn paint_background_images(
        &mut self,
        style: &ComputedStyle,
        indexes: Vec<usize>,
        rect: RectF,
        radius: f32,
    ) {
        let mut rounded = Vec::new();
        for (index, image) in indexes.into_iter().zip(
            style
                .background_image
                .0
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, image)| !matches!(image, ImageSource::None)),
        ) {
            let (layer, image) = image;
            if let Some(item) = self.background_paint_item(style, image, layer, rect, radius) {
                if let Some(mask) = background::rounded_images::corner_mask(&item, rect, radius) {
                    rounded.push((index, mask));
                }
                self.output.items[index] = item;
            }
        }
        // Later items first, so the earlier indexes stay valid.
        rounded.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
        for (index, mask) in rounded {
            self.output
                .items
                .insert(index + 1, DisplayItem::EndMask { bounds: rect });
            self.output.items.insert(index, mask);
        }
    }
}

/// Gives a reserved border or background color the block's final box.
fn settle_rect(item: &mut DisplayItem, used: RectF, used_radius: f32) {
    if let DisplayItem::BorderRect { rect, radius, .. }
    | DisplayItem::SolidRect { rect, radius, .. } = item
    {
        *rect = used;
        *radius = used_radius;
    }
}
