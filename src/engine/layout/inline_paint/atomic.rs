//! Paint of inline images and native controls, with their transform and opacity groups.
use super::*;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn paint_image_atom(&mut self, atom: &InlineAtom, x: f32, atom_y: f32) {
        let InlineAtom::Image {
            resize_box,
            node_id,
            visible,
            inset_x,
            inset_y,
            image_width,
            image_height,
            relative_offset,
            transform,
            opacity,
            ..
        } = atom
        else {
            return;
        };
        let item_start = self.output.items.len();
        let rect = RectF {
            x: x + inset_x + relative_offset.0,
            y: atom_y + inset_y + relative_offset.1,
            width: *image_width,
            height: *image_height,
        };
        self.output.node_bounds.insert(*node_id, rect);
        self.output.resize_boxes.insert(*node_id, *resize_box);
        let node = self.styles.node(*node_id);
        if self.emit_paint && *visible {
            if node
                .as_ref()
                .is_some_and(|node| node.represents_content_navigable())
            {
                self.output.items.push(DisplayItem::EmbeddedFrame {
                    rect,
                    node_id: *node_id,
                });
            } else {
                let style = node.as_ref().map(|node| self.styles.get(node));
                self.push_image(atom, style, rect);
                if let Some(style) = style {
                    self.wrap_filter(style, item_start);
                }
            }
        }
        if let Some(node) = &node {
            self.layout_foreign_objects(node, rect);
        }
        let used = transform
            .clone()
            .moved(f64::from(rect.x), f64::from(rect.y));
        self.apply_image_transform(node.as_ref(), used, item_start);
        let track = self.running_opacity(*node_id);
        self.wrap_opacity(item_start, *opacity, track.as_ref());
    }

    /// Paints the image of `atom` where `object-fit` puts it in its content box, `rect`.
    fn push_image(&mut self, atom: &InlineAtom, style: Option<&ComputedStyle>, rect: RectF) {
        let InlineAtom::Image { url, alt, tint, .. } = atom else {
            return;
        };
        let (painted, clip) = style.map_or((rect, None), |style| {
            let used_size = (rect.width, rect.height);
            let (natural_width, natural_height) = if replaced_size_ignores_natural_size(style) {
                used_size
            } else {
                self.decoded_image(url)
                    .map(|image| (image.width as f32, image.height as f32))
                    .unwrap_or(used_size)
            };
            object::image_paint_geometry(style, rect, natural_width, natural_height)
        });
        let radius = style.map_or(0.0, |style| {
            background::rounded_images::content_radius(style, rect)
        });
        background::rounded_images::push_rounded(
            &mut self.output.items,
            DisplayItem::Image {
                rect: painted,
                clip,
                url: url.clone(),
                alt: alt.clone(),
                tint: *tint,
                pixelated: style.is_some_and(|style| style.image_rendering.is_nearest_neighbor()),
            },
            rect,
            radius,
        );
    }

    fn apply_image_transform(
        &mut self,
        node: Option<&NodeRef>,
        used: transforms::UsedTransform,
        item_start: usize,
    ) {
        if let Some((x, y)) = used.fixed_translation() {
            if let Some(node) = node {
                let end = self.output.items.len();
                self.translate_layout_subtree(Some(node), item_start, end, x, y);
            }
        } else {
            if let Some(node) = node {
                self.transform_geometry(node, used.matrix);
            }
            self.wrap_transform(item_start, used);
        }
    }

    pub(super) fn paint_control_atom(&mut self, atom: &InlineAtom, x: f32, atom_y: f32) {
        let InlineAtom::Control {
            spec,
            inset_x,
            inset_y,
            control_width,
            control_height,
            opacity,
            ..
        } = atom
        else {
            return;
        };
        let item_start = self.output.items.len();
        let rect = RectF {
            x: x + inset_x,
            y: atom_y + inset_y,
            width: *control_width,
            height: *control_height,
        };
        let node_id = spec.node_id;
        self.output.node_bounds.insert(node_id, rect);
        let padding = resolved_edges(spec.padding);
        let borders = resolved_edges(spec.border_width);
        self.output.resize_boxes.insert(
            node_id,
            ResizeBox::from_border(rect.width, rect.height, padding, borders),
        );
        let node = self.styles.node(node_id);
        if !self.emit_paint
            || node
                .as_ref()
                .is_some_and(|node| !self.styles.get(node).visibility)
        {
            return;
        }
        let mut spec = spec.as_ref().clone();
        spec.rect = rect;
        self.push_control(spec);
        if let Some(node) = node {
            let style = self.styles.get(&node);
            let reference = if style.transform_box.uses_content() {
                rect.inset(borders).inset(padding)
            } else {
                rect
            };
            self.apply_transform_matrix(
                node.id(),
                style.transform_from_reference(reference),
                item_start,
            );
        }
        let track = self.running_opacity(node_id);
        self.wrap_opacity(item_start, *opacity, track.as_ref());
    }

    /// Paints a control over its own background, border and icon.
    fn push_control(&mut self, spec: ControlSpec) {
        let items = &mut self.output.items;
        if spec.background_color.alpha > 0 {
            items.push(DisplayItem::SolidRect {
                rect: spec.rect,
                color: spec.background_color,
                radius: spec.border_radius,
            });
        }
        if spec.border_colors.iter().any(|c| c.alpha > 0)
            && spec.border_width.iter().any(|width| *width > 0.0)
        {
            items.push(DisplayItem::BorderRect {
                rect: spec.rect,
                widths: spec.border_width,
                colors: spec.border_colors,
                radius: spec.border_radius,
            });
        }
        if let Some(url) = spec.icon_url.as_ref() {
            items.push(DisplayItem::Image {
                rect: RectF {
                    x: spec.rect.x + (spec.rect.width - spec.icon_width).max(0.0) / 2.0,
                    y: spec.rect.y + (spec.rect.height - spec.icon_height).max(0.0) / 2.0,
                    width: spec.icon_width.min(spec.rect.width).max(0.0),
                    height: spec.icon_height.min(spec.rect.height).max(0.0),
                },
                url: url.clone(),
                alt: String::new(),
                tint: None,
                clip: None,
                pixelated: false,
            });
        }
        items.push(DisplayItem::Control(Box::new(spec)));
    }
}

fn resolved_edges([top, right, bottom, left]: [f32; 4]) -> ResolvedEdges {
    ResolvedEdges {
        top,
        right,
        bottom,
        left,
    }
}
