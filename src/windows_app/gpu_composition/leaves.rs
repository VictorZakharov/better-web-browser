use super::*;
use better_web_browser::engine::css::Color;
use better_web_browser::engine::{PositionedGlyph, RectF};
use std::collections::HashMap;

/// Where the page's CSS boxes land on the target.
#[derive(Clone, Copy)]
struct Placement {
    scale: f32,
    scroll: i32,
}

impl Placement {
    fn rect(self, rect: RectF) -> D2D_RECT_F {
        primitives::rect(rect, self.scroll, self.scale)
    }
}

impl Compositor {
    pub(super) fn paint_leaf(
        &mut self,
        item: &DisplayItem,
        images: &HashMap<String, DecodedImage>,
        glyphs: &HashMap<u32, better_web_browser::renderer_protocol::PresentedGlyphRaster>,
        scale: f32,
        scroll: i32,
        groups: &groups::Groups,
    ) -> Result<(), String> {
        let placement = Placement { scale, scroll };
        match item {
            DisplayItem::SolidRect {
                rect,
                color,
                radius,
            } => self.paint_solid(placement.rect(*rect), *color, *radius * scale, groups),
            DisplayItem::BorderRect {
                rect,
                widths,
                colors,
                radius,
            } => {
                let rect = placement.rect(*rect);
                if !groups.visible(rect) {
                    return Ok(());
                }
                let widths = widths.map(|width| width * scale);
                shapes::paint_border(self, rect, *colors, widths, *radius * scale)
            }
            DisplayItem::Image { .. } => self.paint_image(item, images, placement, groups),
            DisplayItem::Text {
                rect,
                color,
                glyphs: run,
                ..
            } => self.paint_glyphs(*rect, *color, run, glyphs, placement, groups),
            DisplayItem::BackgroundImage {
                clip_rect,
                tile_rect,
                url,
                repeat_x,
                repeat_y,
                pixelated,
            } => {
                if !groups.visible(placement.rect(*clip_rect)) {
                    return Ok(());
                }
                self.paint_background(
                    images,
                    *clip_rect,
                    *tile_rect,
                    url,
                    [*repeat_x, *repeat_y],
                    *pixelated,
                    scale,
                    scroll,
                )
            }
            DisplayItem::Control(spec) => {
                if needs_native_content(spec) && groups.visible(placement.rect(spec.rect)) {
                    return Err("GPU native control content requires bitmap fallback".into());
                }
                Ok(())
            }
            DisplayItem::PaintBoundary { .. }
            | DisplayItem::NodeBoundary { .. }
            | DisplayItem::CssGradient { .. }
            | DisplayItem::CssBoxShadow { .. }
            | DisplayItem::BeginCssMask { .. }
            | DisplayItem::EmbeddedFrame { .. } => Ok(()),
            _ => Err("unhandled GPU page paint group".into()),
        }
    }

    fn paint_solid(
        &mut self,
        rect: D2D_RECT_F,
        color: Color,
        radius: f32,
        groups: &groups::Groups,
    ) -> Result<(), String> {
        if !groups.visible(rect) {
            return Ok(());
        }
        if radius > 0.0 {
            shapes::paint(self, rect, color, radius, None)
        } else {
            primitives::solid(&self.device, rect, color, radius)
        }
    }

    fn paint_image(
        &mut self,
        item: &DisplayItem,
        images: &HashMap<String, DecodedImage>,
        placement: Placement,
        groups: &groups::Groups,
    ) -> Result<(), String> {
        let DisplayItem::Image {
            rect,
            clip,
            url,
            tint,
            pixelated,
            ..
        } = item
        else {
            return Ok(());
        };
        if !groups.visible(placement.rect(clip.unwrap_or(*rect))) {
            return Ok(());
        }
        let bitmap = if let Some(bitmap) = self.frames.bitmap(url) {
            if tint.is_some() || !groups.axis_aligned() {
                return Err("GPU Canvas placement requires bitmap fallback".into());
            }
            Some(bitmap.clone())
        } else {
            images
                .get(url)
                .map(|image| {
                    self.images.get(
                        &self.device,
                        url,
                        image,
                        tint.map(|color| [color.red, color.green, color.blue, color.alpha]),
                    )
                })
                .transpose()?
        };
        let Some(bitmap) = bitmap else {
            return Ok(());
        };
        if let Some(clip) = clip {
            primitives::push_clip(&self.device, &placement.rect(*clip));
        }
        primitives::draw(
            &self.device,
            &bitmap,
            primitives::image_rect(*rect, placement.scroll, placement.scale),
            primitives::Sampling::image(*pixelated),
        );
        if clip.is_some() {
            unsafe {
                self.device.d2d.PopAxisAlignedClip();
            }
        }
        Ok(())
    }

    fn paint_glyphs(
        &mut self,
        rect: RectF,
        color: Color,
        run: &[PositionedGlyph],
        glyphs: &HashMap<u32, better_web_browser::renderer_protocol::PresentedGlyphRaster>,
        placement: Placement,
        groups: &groups::Groups,
    ) -> Result<(), String> {
        let Placement { scale, scroll } = placement;
        for glyph in run {
            let Some(resource) = glyphs
                .get(&glyph.raster_id)
                .filter(|resource| resource.color == glyph.color)
            else {
                continue;
            };
            // Glyph rasters already have final physical DPI. Match the
            // native run's independent placement rounding and draw 1:1.
            let left = (rect.x * scale).round() + (glyph.x * scale).round();
            let top = (rect.y * scale).round() + (glyph.y * scale).round() - scroll as f32;
            let destination = D2D_RECT_F {
                left,
                top,
                right: left + resource.image.width as f32,
                bottom: top + resource.image.height as f32,
            };
            if !groups.visible(destination) {
                continue;
            }
            let tint =
                (!resource.color).then_some([color.red, color.green, color.blue, color.alpha]);
            let bitmap = self.images.get(
                &self.device,
                &format!("glyph:{}", glyph.raster_id),
                &resource.image,
                tint,
            )?;
            primitives::draw(
                &self.device,
                &bitmap,
                destination,
                primitives::Sampling::Native,
            );
        }
        Ok(())
    }
}

fn needs_native_content(spec: &better_web_browser::engine::ControlSpec) -> bool {
    !spec.authored_content && !spec.kind.is_checkable()
}
