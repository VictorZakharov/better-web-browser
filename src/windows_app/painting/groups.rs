//! One stack preserves destination ownership across mixed opacity and mask groups.
use super::super::platform::*;
use super::{
    masking::MaskLayer,
    opacity::{OpacityLayer, OpacityLayerStart},
    page::PageView,
};
use better_web_browser::engine::{DecodedImage, DisplayItem, RectF, affine::Affine2D};
use std::collections::HashMap;

/// Off-screen pixels all open layers of one paint may hold together.
const MAX_LAYER_BYTES: usize = 64 * 1024 * 1024;

enum Layer {
    Opacity(OpacityLayer),
    Mask(MaskLayer),
    Transform { dc: Hdc, saved: i32 },
}
#[derive(Default)]
pub(super) struct PaintGroups {
    layers: Vec<(Layer, usize)>,
    skipped: usize,
    bytes: usize,
}
impl PaintGroups {
    pub(super) fn dc(&self, root: Hdc) -> Hdc {
        self.layers
            .iter()
            .rev()
            .find_map(|(layer, _)| match layer {
                Layer::Opacity(v) => v.dc(),
                Layer::Mask(v) => Some(v.dc()),
                Layer::Transform { .. } => None,
            })
            .unwrap_or(root)
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn handle(
        &mut self,
        item: &DisplayItem,
        root: Hdc,
        images: &HashMap<String, DecodedImage>,
        scroll_y: i32,
        toolbar: i32,
        scale: f32,
        content: &Rect,
        dirty: &Rect,
    ) -> bool {
        let view = PageView {
            scroll_y,
            toolbar_height: toolbar,
            scale,
            content,
            dirty,
        };
        let begin = matches!(
            item,
            DisplayItem::BeginOpacity { .. }
                | DisplayItem::BeginMask { .. }
                | DisplayItem::BeginTransform { .. }
        );
        let end = matches!(
            item,
            DisplayItem::EndOpacity { .. }
                | DisplayItem::EndMask { .. }
                | DisplayItem::EndTransform { .. }
        );
        if self.skipped > 0 {
            self.skipped = self.skipped + usize::from(begin) - usize::from(end);
            return true;
        }
        let dc = self.dc(root);
        match item {
            DisplayItem::BeginTransform { matrix, .. } => {
                self.begin_transform(dc, matrix, &view);
            }
            DisplayItem::BeginOpacity {
                bounds, opacity, ..
            } => self.begin_opacity(dc, *bounds, *opacity, &view),
            DisplayItem::BeginMask { bounds, url } => {
                self.begin_mask(dc, *bounds, images.get(url), &view);
            }
            _ if end => self.end_layer(),
            _ => return false,
        }
        true
    }

    /// Bytes a layer over `bounds` needs, or `None` when it is hidden or over budget.
    unsafe fn admit_layer(&self, dc: Hdc, bounds: RectF, view: &PageView<'_>) -> Option<usize> {
        let rect = view.screen_rect(bounds);
        if !super::visibility::drawable(dc, rect) {
            return None;
        }
        let bytes =
            super::opacity::intersection(super::affine::device_bounds(dc, rect), *view.content)
                .and_then(|r| super::opacity::intersection(r, *view.dirty))
                .map_or(0, |r| r.width() as usize * r.height() as usize * 4);
        (self.bytes.saturating_add(bytes) <= MAX_LAYER_BYTES).then_some(bytes)
    }

    unsafe fn begin_transform(&mut self, dc: Hdc, matrix: &Affine2D, view: &PageView<'_>) {
        let matrix = super::affine::matrix(dc).then_local(super::affine::screen_matrix(
            *matrix,
            view.scroll_y,
            view.toolbar_height,
            view.scale,
        ));
        let saved = SaveDC(dc);
        if saved == 0 || matrix.inverse().is_none() || !super::affine::set(dc, matrix) {
            if saved != 0 {
                RestoreDC(dc, saved);
            }
            self.skipped = 1;
        } else {
            self.layers.push((Layer::Transform { dc, saved }, 0));
        }
    }

    unsafe fn begin_opacity(&mut self, dc: Hdc, bounds: RectF, opacity: f32, view: &PageView<'_>) {
        let Some(bytes) = self.admit_layer(dc, bounds, view) else {
            self.skipped = 1;
            return;
        };
        if opacity <= 0.0 {
            self.skipped = 1;
            return;
        }
        match OpacityLayer::begin(
            dc,
            bounds,
            opacity,
            view.scroll_y,
            view.toolbar_height,
            view.scale,
            view.content,
            view.dirty,
        ) {
            OpacityLayerStart::Hidden => self.skipped = 1,
            OpacityLayerStart::Layer(layer) => self.push(Layer::Opacity(layer), bytes),
        }
    }

    unsafe fn begin_mask(
        &mut self,
        dc: Hdc,
        bounds: RectF,
        mask: Option<&DecodedImage>,
        view: &PageView<'_>,
    ) {
        let layer = self.admit_layer(dc, bounds, view).and_then(|bytes| {
            MaskLayer::begin(
                dc,
                bounds,
                mask?,
                view.scroll_y,
                view.toolbar_height,
                view.scale,
                view.content,
                view.dirty,
            )
            .map(|layer| (layer, bytes))
        });
        match layer {
            Some((layer, bytes)) => self.push(Layer::Mask(layer), bytes),
            None => self.skipped = 1,
        }
    }

    fn push(&mut self, layer: Layer, bytes: usize) {
        self.layers.push((layer, bytes));
        self.bytes += bytes;
    }

    unsafe fn end_layer(&mut self) {
        if let Some((layer, bytes)) = self.layers.pop() {
            self.bytes -= bytes;
            layer.finish();
        }
    }
}

impl Layer {
    unsafe fn finish(self) {
        match self {
            Self::Opacity(v) => v.finish(),
            Self::Mask(v) => v.finish(),
            Self::Transform { dc, saved } => {
                RestoreDC(dc, saved);
            }
        }
    }
}

impl Drop for PaintGroups {
    fn drop(&mut self) {
        // Balanced IPC ranges normally finish every layer. Keep GDI ownership
        // recoverable even if a traversal is interrupted during shutdown.
        while let Some((layer, _)) = self.layers.pop() {
            unsafe { layer.finish() }
        }
    }
}

#[cfg(test)]
mod tests;
