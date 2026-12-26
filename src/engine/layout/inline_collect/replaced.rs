//! Inline replaced-element collection and intrinsic image sizing.
use super::*;

/// The size a replaced element takes on its own.
struct NaturalSize {
    width: f32,
    height: f32,
    /// The part of it that a ratio can be taken from. Iframes have 300x150 fallback dimensions,
    /// not a natural aspect ratio.
    ratio: Option<(f32, f32)>,
}

/// The edges between a replaced element's margin box and its content box.
struct ReplacedEdges {
    margin: ResolvedEdges,
    padding: ResolvedEdges,
    border: ResolvedEdges,
}

impl ReplacedEdges {
    fn resolve(style: &ComputedStyle, width: f32) -> Self {
        Self {
            margin: style.margin.resolve(width, style.font_size),
            padding: style.padding.resolve(width, style.font_size),
            border: style.border_width.resolve(width, style.font_size),
        }
    }

    fn resize_box(&self, width: f32, height: f32) -> ResizeBox {
        ResizeBox::from_content(width, height, self.padding, self.border)
    }

    /// The transform of a content box of this size, relative to that box.
    fn transform(
        &self,
        style: &ComputedStyle,
        width: f32,
        height: f32,
    ) -> transforms::UsedTransform {
        let Self {
            padding, border, ..
        } = self;
        style.transform_from_reference(if style.transform_box.uses_content() {
            RectF {
                x: 0.0,
                y: 0.0,
                width,
                height,
            }
        } else {
            RectF {
                x: -padding.left - border.left,
                y: -padding.top - border.top,
                width: width + padding.horizontal() + border.horizontal(),
                height: height + padding.vertical() + border.vertical(),
            }
        })
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(in crate::engine::layout) fn collect_image(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        output: &mut Vec<InlineAtom>,
        containing_block: InlineContainingBlock,
    ) {
        let frame = node.content_navigable_size();
        let url = if frame.is_some() {
            Some(String::new())
        } else {
            self.image_url_for(node)
        };
        let natural = self.natural_image_size(node, style, url.as_deref(), frame);
        let edges = ReplacedEdges::resolve(style, containing_block.width);
        let (width, height) = self.used_image_size(node, style, &natural, &edges, containing_block);
        let ReplacedEdges {
            margin,
            padding,
            border,
        } = &edges;
        let outer_width = width + margin.horizontal() + padding.horizontal() + border.horizontal();
        let outer_height = height + margin.vertical() + padding.vertical() + border.vertical();
        let resize_box = edges.resize_box(width, height);
        output.push(match url {
            Some(url) => InlineAtom::Image {
                url,
                resize_box,
                alt: node.attr("alt").unwrap_or_default(),
                tint: None,
                node_id: node_id(node),
                visible: style.visibility,
                width: outer_width,
                height: outer_height,
                inset_x: margin.left + padding.left + border.left,
                inset_y: margin.top + padding.top + border.top,
                image_width: width,
                image_height: height,
                relative_offset: relative_replaced_offset(style, containing_block),
                transform: edges.transform(style, width, height),
                opacity: style.opacity,
            },
            // An img without src is still a replaced element. Retaining its box is required for
            // geometry APIs and for IntersectionObserver-driven lazy source assignment.
            None => InlineAtom::Placeholder {
                width: outer_width,
                resize_box,
                height: outer_height,
                node_id: Some(node_id(node)),
            },
        });
    }

    fn natural_image_size(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        url: Option<&str>,
        frame: Option<(f32, f32)>,
    ) -> NaturalSize {
        let decoded = url
            .filter(|_| !replaced_size_ignores_natural_size(style))
            .and_then(|url| self.decoded_image(url));
        let canvas = (node.tag_name() == Some("canvas"))
            .then(|| crate::engine::page::canvas_intrinsic_size(node));
        let placeholder = node.tag_name() == Some("video")
            && url == Some(crate::engine::page::MEDIA_VIDEO_PLACEHOLDER);
        let (width, height) = if let Some((width, height)) = canvas {
            (width as f32, height as f32)
        } else if let Some(size) = frame {
            size
        } else if placeholder {
            (300.0, 150.0)
        } else {
            decoded.map_or((16.0, 16.0), |image| {
                (image.width as f32, image.height as f32)
            })
        };
        let (width, height) = (style.effective_zoom * width, style.effective_zoom * height);
        let unloaded = decoded.is_none() && canvas.is_none() && !placeholder;
        NaturalSize {
            width,
            height,
            ratio: frame
                .is_none()
                .then_some((width, height))
                .filter(|_| aspect_ratio::uses_placeholder_ratio(style, unloaded)),
        }
    }

    /// The content-box size: what is specified, else what the ratio or the image gives.
    fn used_image_size(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        natural: &NaturalSize,
        edges: &ReplacedEdges,
        containing_block: InlineContainingBlock,
    ) -> (f32, f32) {
        let specified = |attribute, length: &Length, basis| {
            resolve_replaced_length(node, attribute, length.clone(), basis, style.font_size).map(
                |value| {
                    if *length == Length::Auto {
                        value * style.effective_zoom
                    } else {
                        value
                    }
                },
            )
        };
        let specified_width = specified("width", &style.width, Some(containing_block.width));
        let specified_height = specified("height", &style.height, containing_block.height);
        let horizontal_insets = edges.padding.horizontal() + edges.border.horizontal();
        let vertical_insets = edges.padding.vertical() + edges.border.vertical();
        let (width, height) = match (specified_width, specified_height) {
            (Some(width), None) => {
                let height = aspect_ratio::height_from_width(
                    style,
                    natural.ratio,
                    width,
                    horizontal_insets,
                    vertical_insets,
                );
                (width, height.unwrap_or(natural.height))
            }
            (None, Some(height)) => {
                let width = aspect_ratio::width_from_height(
                    style,
                    natural.ratio,
                    height,
                    horizontal_insets,
                    vertical_insets,
                );
                (width.unwrap_or(natural.width), height)
            }
            (width, height) => (
                width.unwrap_or(natural.width),
                height.unwrap_or(natural.height),
            ),
        };
        replaced_constraints::constrain(
            width,
            height,
            specified_width.is_none(),
            specified_height.is_none(),
            style,
            containing_block,
            &self.viewport,
        )
    }

    pub(in crate::engine::layout) fn collect_svg(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        output: &mut Vec<InlineAtom>,
        containing_block: InlineContainingBlock,
    ) {
        let key = inline_svg_key(node);
        let dimensions = self.image_dimensions(&key);
        let (intrinsic_width, intrinsic_height) = dimensions
            .map(|(width, height)| (width as f32, height as f32))
            .unwrap_or((300.0, 150.0));
        let (width, height) = resolve_svg_replaced_size(
            node,
            style,
            containing_block,
            intrinsic_width,
            intrinsic_height,
        );
        let edges = ReplacedEdges::resolve(style, containing_block.width);
        let resize_box = edges.resize_box(width, height);
        if dimensions.is_none() {
            output.push(InlineAtom::Placeholder {
                width,
                resize_box,
                height,
                node_id: Some(node_id(node)),
            });
            return;
        }
        let ReplacedEdges {
            margin,
            padding,
            border,
        } = &edges;
        output.push(InlineAtom::Image {
            url: key,
            resize_box,
            alt: node.attr("aria-label").unwrap_or_default(),
            tint: None,
            node_id: node_id(node),
            visible: style.visibility,
            width: width + margin.horizontal() + border.horizontal() + padding.horizontal(),
            height: height + margin.vertical() + border.vertical() + padding.vertical(),
            inset_x: margin.left + border.left + padding.left,
            inset_y: margin.top + border.top + padding.top,
            image_width: width,
            image_height: height,
            relative_offset: relative_replaced_offset(style, containing_block),
            transform: edges.transform(style, width, height),
            opacity: style.opacity,
        });
    }
}
