//! Max-content width of block content whose floats share lines.
//
// Without line breaks, floats stand beside each other and beside the text that follows them, so
// their widths add up until something clears them or an in-flow block starts a line of its own.
// https://drafts.csswg.org/css-sizing-3/#max-content
// CSS 2.2 §10.3.5 leaves the exact sum open; this is the one Blink, Gecko and WebKit agree on.
use super::*;

#[derive(Default)]
pub(in crate::engine::layout) struct FloatRun {
    left: f32,
    right: f32,
    widest: f32,
}

impl FloatRun {
    /// Adds a float's outer width to its side of the current line.
    pub(in crate::engine::layout) fn float(&mut self, style: &ComputedStyle, width: f32) {
        self.clear(style.clear);
        let side = if style.float == Float::Right {
            &mut self.right
        } else {
            &mut self.left
        };
        *side += width.max(0.0);
        self.widest = self.widest.max(self.width());
    }

    /// The floats beside the next line.
    pub(in crate::engine::layout) fn width(&self) -> f32 {
        self.left + self.right
    }

    /// Adds an in-flow block. Only one with its own formatting context stands beside floats; the
    /// contents of any other flow around them.
    pub(in crate::engine::layout) fn block(&mut self, style: &ComputedStyle, width: f32) {
        self.clear(style.clear);
        let beside = if establishes_context(style) {
            self.width()
        } else {
            0.0
        };
        self.line(beside + width);
    }

    /// Ends the current line, whose width includes the floats beside it.
    pub(in crate::engine::layout) fn line(&mut self, width: f32) {
        self.widest = self.widest.max(width);
        self.left = 0.0;
        self.right = 0.0;
    }

    pub(in crate::engine::layout) fn widest(&self) -> f32 {
        self.widest
    }

    fn clear(&mut self, clear: Clear) {
        if clear.includes(Float::Left) {
            self.left = 0.0;
        }
        if clear.includes(Float::Right) {
            self.right = 0.0;
        }
    }
}
