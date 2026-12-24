//! The viewport as layout reads it.
//
// Most boxes depend on the window only through the width their containing block passes down, so
// a retained result need not be dropped because the window changed size: entering full screen on
// a maximized window changes the height alone, and every paragraph keeps its lines. Layout
// therefore takes the viewport from here, which notes each axis as it is read, and a result that
// a cache may return later records the ones it depended on (`layout_reads`).
//
// Computed styles have their viewport units resolved already, so a change to those reaches a
// retained result through its style generation instead.
use super::layout_reads::LayoutRead;
use super::*;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

/// The viewport axes read since they were last taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::engine::layout) struct ViewportReads {
    pub(in crate::engine::layout) width: bool,
    pub(in crate::engine::layout) height: bool,
}

impl ViewportReads {
    pub(in crate::engine::layout) const HEIGHT: Self = Self {
        width: false,
        height: true,
    };
    pub(in crate::engine::layout) const BOTH: Self = Self {
        width: true,
        height: true,
    };
}

/// Clones share their reads, so a nested engine that measures a box reads for the enclosing one.
#[derive(Clone, Debug)]
pub(in crate::engine::layout) struct LayoutViewport {
    rect: RectF,
    reads: Rc<Cell<ViewportReads>>,
}

impl LayoutViewport {
    pub(in crate::engine::layout) fn new(width: f32, height: f32) -> Self {
        Self {
            rect: RectF {
                x: 0.0,
                y: 0.0,
                width: width.max(1.0),
                height: height.max(1.0),
            },
            reads: Rc::default(),
        }
    }

    pub(in crate::engine::layout) fn width(&self) -> f32 {
        self.note(ViewportReads {
            width: true,
            height: false,
        });
        self.rect.width
    }

    pub(in crate::engine::layout) fn height(&self) -> f32 {
        self.note(ViewportReads::HEIGHT);
        self.rect.height
    }

    /// The initial containing block.
    pub(in crate::engine::layout) fn rect(&self) -> RectF {
        self.note(ViewportReads::BOTH);
        self.rect
    }

    /// The viewport without reading it, for a value whose use calls `width` or `height`.
    pub(in crate::engine::layout) fn unread(&self) -> RectF {
        self.rect
    }

    /// The sum of a calculation's viewport-unit terms.
    pub(in crate::engine::layout) fn units(&self, vw: f32, vh: f32, vmin: f32, vmax: f32) -> f32 {
        if [vw, vh, vmin, vmax].iter().all(|value| *value == 0.0) {
            return 0.0;
        }
        let (width, height) = (self.width(), self.height());
        width * vw / 100.0
            + height * vh / 100.0
            + width.min(height) * vmin / 100.0
            + width.max(height) * vmax / 100.0
    }

    /// `length` with its viewport units, inside a math function too, resolved to pixels.
    pub(in crate::engine::layout) fn resolve_units(&self, length: Length) -> Length {
        match length {
            Length::Math(value) => value
                .map_lengths(&|length| self.resolve_units(length.clone()))
                .into_length(),
            length if length.has_viewport_units() => {
                length.resolve_viewport_units(self.width(), self.height())
            }
            length => length,
        }
    }

    /// `length` resolved against the viewport's height, which only a percentage reads.
    pub(in crate::engine::layout) fn resolve_against_height(
        &self,
        length: &Length,
        font_size: f32,
    ) -> Option<f32> {
        if length.has_percentage() {
            self.height();
        }
        length.resolve(self.rect.height, font_size)
    }

    /// As `resolve_against_height`, for the width.
    pub(in crate::engine::layout) fn resolve_against_width(
        &self,
        length: &Length,
        font_size: f32,
    ) -> Option<f32> {
        if length.has_percentage() {
            self.width();
        }
        length.resolve(self.rect.width, font_size)
    }

    pub(super) fn take_reads(&self) -> ViewportReads {
        self.reads.take()
    }

    /// The reads made since a frame opened, which `enclosing` had been read by then.
    pub(super) fn close_frame(
        &self,
        enclosing: ViewportReads,
    ) -> impl Iterator<Item = LayoutRead> + use<> {
        let read = self.take_reads();
        self.note(enclosing);
        let (width, height) = bits((self.rect.width, self.rect.height));
        read.width
            .then_some(LayoutRead::ViewportWidth(width))
            .into_iter()
            .chain(read.height.then_some(LayoutRead::ViewportHeight(height)))
    }

    /// Adds `reads` to the ones made here.
    pub(in crate::engine::layout) fn note(&self, reads: ViewportReads) {
        let own = self.reads.get();
        self.reads.set(ViewportReads {
            width: own.width || reads.width,
            height: own.height || reads.height,
        });
    }
}

fn bits((width, height): (f32, f32)) -> (u32, u32) {
    (width.to_bits(), height.to_bits())
}

/// Reads confirmed to hold during one layout pass. Layout does not change the document, so a
/// read that holds once holds for the rest of the pass. Nested cached results record the same
/// reads (a grid's probe and the retained content inside it each hold every read of that
/// content), and after any document change each read is otherwise rechecked, walking its
/// node's ancestors, once per result that recorded it.
#[derive(Debug, Default)]
pub(in crate::engine::layout) struct HeldReads {
    pub(super) reads: HashSet<LayoutRead>,
    /// The viewport of the pass, as bits.
    pub(super) viewport: (u32, u32),
}

impl HeldReads {
    pub(super) fn begin_pass(&mut self, (width, height): (f32, f32)) {
        self.reads.clear();
        self.viewport = bits((width.max(1.0), height.max(1.0)));
    }
}
