//! Block-level replaced image sizing and display-list emission.

use super::super::*;

pub(super) struct BlockImage {
    url: String,
    intrinsic_width: f32,
    intrinsic_height: f32,
    tint: Option<Color>,
    alt: String,
    available: bool,
    embedded_frame: bool,
    /// The size is a placeholder for an image that has not loaded, not its natural size.
    unloaded: bool,
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn block_image(&self, node: &NodeRef) -> Option<BlockImage> {
        let mut image = self.unzoomed_block_image(node)?;
        let scale = self.styles.get(node).effective_zoom;
        image.intrinsic_width *= scale;
        image.intrinsic_height *= scale;
        Some(image)
    }

    fn unzoomed_block_image(&self, node: &NodeRef) -> Option<BlockImage> {
        let image_input = node.tag_name() == Some("input")
            && node
                .attr("type")
                .is_some_and(|kind| kind.eq_ignore_ascii_case("image"))
            && node.attr("src").is_some_and(|src| !src.trim().is_empty());
        let canvas = node.tag_name() == Some("canvas") && self.page.canvas_is_replaced();
        let frame = node.content_navigable_size();
        if !(image_input
            || canvas
            || frame.is_some()
            || matches!(node.tag_name(), Some("img" | "image" | "video" | "svg")))
        {
            return None;
        }
        if let Some((intrinsic_width, intrinsic_height)) = frame {
            return Some(BlockImage {
                url: String::new(),
                intrinsic_width,
                intrinsic_height,
                tint: None,
                alt: String::new(),
                available: true,
                embedded_frame: true,
                unloaded: false,
            });
        }
        if node.tag_name() == Some("svg") {
            let url = inline_svg_key(node);
            let dimensions = self.image_dimensions(&url);
            let (intrinsic_width, intrinsic_height) = dimensions
                .map(|(width, height)| (width as f32, height as f32))
                .unwrap_or((300.0, 150.0));
            return Some(BlockImage {
                url,
                intrinsic_width,
                intrinsic_height,
                tint: None,
                alt: node.attr("aria-label").unwrap_or_default(),
                available: dimensions.is_some(),
                embedded_frame: false,
                unloaded: false,
            });
        }
        if node.tag_name() == Some("canvas") {
            let (width, height) = crate::engine::page::canvas_intrinsic_size(node);
            let image = self.image_url_for(node);
            return Some(BlockImage {
                url: image.clone().unwrap_or_default(),
                intrinsic_width: width as f32,
                intrinsic_height: height as f32,
                tint: None,
                alt: String::new(),
                available: image.is_some(),
                embedded_frame: false,
                unloaded: false,
            });
        }
        let url = self.image_url_for(node)?;
        let default_size = if node.tag_name() == Some("video") {
            (300.0, 150.0)
        } else {
            (16.0, 16.0)
        };
        let decoded = if url == crate::engine::page::MEDIA_VIDEO_PLACEHOLDER
            || replaced_size_ignores_natural_size(self.styles.get(node))
        {
            None
        } else {
            Some(self.decoded_image(&url))
        };
        let (intrinsic_width, intrinsic_height) = decoded
            .flatten()
            .map(|image| (image.width as f32, image.height as f32))
            .unwrap_or(default_size);
        Some(BlockImage {
            url,
            intrinsic_width,
            intrinsic_height,
            tint: None,
            alt: node.attr("alt").unwrap_or_default(),
            available: true,
            embedded_frame: false,
            unloaded: decoded.is_some_and(|image| image.is_none()),
        })
    }
}

impl BlockImage {
    /// The natural size a preferred aspect ratio transfers through; see
    /// `aspect_ratio::natural_size`.
    fn natural_size(&self, style: &ComputedStyle) -> Option<(f32, f32)> {
        (!self.embedded_frame)
            .then_some((self.intrinsic_width, self.intrinsic_height))
            .filter(|_| aspect_ratio::uses_placeholder_ratio(style, self.unloaded))
    }

    pub(super) fn outer_width(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        percentage_basis: f32,
        percentage_height_basis: Option<f32>,
        horizontal_insets: f32,
        vertical_insets: f32,
    ) -> f32 {
        let natural = self.natural_size(style);
        let specified_width = self.resolve_length(
            node,
            "width",
            style.width.clone(),
            Some(percentage_basis),
            style,
        );
        let specified_height = self.resolve_length(
            node,
            "height",
            style.height.clone(),
            percentage_height_basis,
            style,
        );
        let content_width = specified_width
            .or_else(|| {
                specified_height.and_then(|height| {
                    aspect_ratio::width_from_height(
                        style,
                        natural,
                        height,
                        horizontal_insets,
                        vertical_insets,
                    )
                })
            })
            .unwrap_or(if node.tag_name() == Some("svg") {
                percentage_basis
            } else {
                self.intrinsic_width
            });
        content_width + horizontal_insets
    }

    pub(super) fn content_height(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        content_width: f32,
        percentage_basis: Option<f32>,
        horizontal_insets: f32,
        vertical_insets: f32,
    ) -> f32 {
        let scaled_height = if node.tag_name() == Some("svg") {
            percentage_basis.unwrap_or_else(|| {
                aspect_ratio::height_from_width(
                    style,
                    Some((self.intrinsic_width, self.intrinsic_height)),
                    content_width,
                    horizontal_insets,
                    vertical_insets,
                )
                .unwrap_or(self.intrinsic_height)
            })
        } else if self.intrinsic_width > 0.0 && !self.embedded_frame {
            // The used width can be smaller than the intrinsic width even when
            // `width` computes to auto (for example after max-width clamps it).
            // Auto height follows that used width and the intrinsic ratio.
            aspect_ratio::height_from_width(
                style,
                self.natural_size(style),
                content_width,
                horizontal_insets,
                vertical_insets,
            )
            .unwrap_or(self.intrinsic_height)
        } else {
            self.intrinsic_height
        };
        self.resolve_length(
            node,
            "height",
            style.height.clone(),
            percentage_basis,
            style,
        )
        .unwrap_or(scaled_height)
    }

    fn resolve_length(
        &self,
        node: &NodeRef,
        attribute: &str,
        css: Length,
        percentage_basis: Option<f32>,
        style: &ComputedStyle,
    ) -> Option<f32> {
        let from_attribute = css == Length::Auto;
        let resolved = if node.tag_name() == Some("svg") {
            resolve_svg_replaced_length(node, attribute, css, percentage_basis, style.font_size)
        } else {
            resolve_replaced_length(node, attribute, css, percentage_basis, style.font_size)
        };
        resolved.map(|v| {
            if from_attribute {
                v * style.effective_zoom
            } else {
                v
            }
        })
    }

    pub(super) fn paint(
        self,
        node: &NodeRef,
        output: &mut LayoutOutput,
        style: &ComputedStyle,
        rect: RectF,
    ) {
        if !self.available {
            return;
        }
        if self.embedded_frame {
            output.items.push(DisplayItem::EmbeddedFrame {
                rect,
                node_id: node.id(),
            });
            return;
        }
        let (painted, clip) = super::super::object::image_paint_geometry(
            style,
            rect,
            self.intrinsic_width,
            self.intrinsic_height,
        );
        super::super::background::rounded_images::push_rounded(
            &mut output.items,
            DisplayItem::Image {
                rect: painted,
                clip,
                url: self.url,
                alt: self.alt,
                tint: self.tint,
                pixelated: style.image_rendering.is_nearest_neighbor(),
            },
            rect,
            super::super::background::rounded_images::content_radius(style, rect),
        );
    }
}
