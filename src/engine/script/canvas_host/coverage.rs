//! Shared bounded native source coverage, independent of paint/clip/opacity.
//!
//! Every pixel gets the area of itself that the shape covers. The outline is swept from top to
//! bottom in bands that no edge starts, ends or crosses another in. There the winding rule names
//! the edges where the inside begins and ends, and each adds its signed area to the cells it
//! passes; a running sum along the row then gives the coverage. Overlapping parts of a shape
//! count once, and no sample grid limits the shades of an edge.

use resvg::tiny_skia::{FillRule, Path};

mod edges;
use edges::Edge;

/// Bands in which edges cross are divided down to this height.
const FINEST_BAND: f64 = 1.0 / 16.0;

pub(super) struct Region {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
}

impl Region {
    pub fn pixels(&self) -> Option<usize> {
        let pixels = (self.width as usize).checked_mul(self.height as usize)?;
        (pixels > 0
            && pixels <= crate::limits::MAX_CANVAS_PIXELS
            && self.width <= 16384
            && self.height <= 16384
            && self.left.unsigned_abs() <= 16384
            && self.top.unsigned_abs() <= 16384)
            .then_some(pixels)
    }

    pub fn rasterize(&self, path: Option<&Path>, rule: FillRule) -> Option<Vec<u8>> {
        let mut output = vec![0; self.pixels()?];
        let edges = path.map_or_else(Vec::new, |path| edges::of(path, self));
        let mut row = Row::new(&mut output, self.width as usize);
        sweep(&edges, rule, &mut row);
        row.finish();
        Some(output)
    }
}

/// `edges` are sorted by their upper end and lie between the region's first and last row.
fn sweep(edges: &[Edge], rule: FillRule, row: &mut Row<'_>) {
    let inside = |winding: i32| match rule {
        FillRule::Winding => winding != 0,
        FillRule::EvenOdd => winding % 2 != 0,
    };
    let mut waiting = edges.iter().peekable();
    let mut active: Vec<Crossing<'_>> = Vec::new();
    let mut y = 0.0;
    loop {
        active.retain(|crossing| crossing.edge.bottom > y);
        if active.is_empty() {
            match waiting.peek() {
                Some(edge) => y = edge.top,
                None => return,
            }
        }
        while let Some(edge) = waiting.next_if(|edge| edge.top <= y) {
            active.push(Crossing {
                edge,
                from: 0.0,
                to: 0.0,
            });
        }
        let mut next = y.floor() + 1.0;
        if let Some(edge) = waiting.peek() {
            next = next.min(edge.top);
        }
        for crossing in &active {
            next = next.min(crossing.edge.bottom);
        }
        // The order in the middle of a finest band stands for all of it.
        while !place(&mut active, y, next) && next - y > FINEST_BAND {
            next = (y + next) / 2.0;
        }
        row.enter(y as usize);
        let mut winding = 0;
        for crossing in &active {
            let before = inside(winding);
            winding += crossing.edge.direction;
            match (before, inside(winding)) {
                (false, true) => row.edge(next - y, crossing.from, crossing.to),
                (true, false) => row.edge(y - next, crossing.from, crossing.to),
                _ => {}
            }
        }
        y = next;
    }
}

/// An edge inside the current band, with its positions at the band's top and bottom.
struct Crossing<'a> {
    edge: &'a Edge,
    from: f64,
    to: f64,
}

/// Orders the edges of a band from left to right. Returns false if two of them cross in it.
fn place(active: &mut [Crossing<'_>], top: f64, bottom: f64) -> bool {
    for index in 0..active.len() {
        let crossing = &mut active[index];
        crossing.from = crossing.edge.x(top);
        crossing.to = crossing.edge.x(bottom);
        // Nearly sorted: the order seldom changes from one band to the next.
        let mut at = index;
        while at > 0 && active[at - 1].from + active[at - 1].to > active[at].from + active[at].to {
            active.swap(at - 1, at);
            at -= 1;
        }
    }
    const SAME: f64 = 1e-6;
    active
        .windows(2)
        .all(|pair| pair[0].from <= pair[1].from + SAME && pair[0].to <= pair[1].to + SAME)
}

/// The row being swept. Its cells hold how much the coverage changes from pixel to pixel.
struct Row<'a> {
    output: &'a mut [u8],
    width: usize,
    index: usize,
    /// More than the pixels: an edge on the right border puts its remainder there.
    cells: Vec<f32>,
    /// The first cell written and the end of the last one; the first is larger when none was.
    touched: (usize, usize),
}

const UNTOUCHED: (usize, usize) = (usize::MAX, 0);

impl<'a> Row<'a> {
    fn new(output: &'a mut [u8], width: usize) -> Self {
        Self {
            output,
            width,
            index: 0,
            cells: vec![0.0; width + 2],
            touched: UNTOUCHED,
        }
    }

    fn enter(&mut self, index: usize) {
        if index != self.index {
            self.finish();
            self.index = index;
        }
    }

    /// Turns the cells into the row's coverage and clears them.
    fn finish(&mut self) {
        let (start, end) = std::mem::replace(&mut self.touched, UNTOUCHED);
        if start >= end {
            return;
        }
        let output = &mut self.output[self.index * self.width..][..self.width];
        let cells = &mut self.cells[start..end];
        let mut covered = 0.0f32;
        for (output, cell) in output[start.min(self.width)..].iter_mut().zip(&*cells) {
            covered += cell;
            *output = (covered.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
        cells.fill(0.0);
    }

    /// Adds an edge that passes `height` of the row between two positions.
    fn edge(&mut self, height: f64, from: f64, to: f64) {
        let width = self.width as f64;
        let (left, right) = if from < to { (from, to) } else { (to, from) };
        // Left of the region an edge counts for the whole row, right of it for nothing.
        if right <= 0.0 || left >= width {
            let border = if right <= 0.0 { 0.0 } else { width };
            return self.cross(height, border, border);
        }
        let share = |length: f64| height * length / (right - left);
        let (mut inner, mut start, mut end) = (height, left, right);
        if left < 0.0 {
            self.cross(share(-left), 0.0, 0.0);
            inner -= share(-left);
            start = 0.0;
        }
        if right > width {
            self.cross(share(right - width), width, width);
            inner -= share(right - width);
            end = width;
        }
        self.cross(inner, start, end);
    }

    /// `edge` for positions inside the region, from left to right.
    fn cross(&mut self, height: f64, left: f64, right: f64) {
        let first = left as usize;
        let last = (right.ceil() as usize).max(first + 1);
        self.touched = (self.touched.0.min(first), self.touched.1.max(last + 1));
        let cells = &mut self.cells[first..=last];
        if let [cell, after] = cells {
            let share = height * ((left + right) / 2.0 - first as f64);
            *cell += (height - share) as f32;
            *after += share as f32;
            return;
        }
        // The area right of the edge in each pixel, as the change from the pixel before.
        let slope = height / (right - left);
        let mut earlier = 0.0;
        for (index, cell) in (first..).zip(cells) {
            let (start, end) = (left.max(index as f64), right.min((index + 1) as f64));
            let area = if start < end {
                let passed = ((start + end) / 2.0 - left) * slope;
                passed * (end - start) + (end - left) * slope * ((index + 1) as f64 - end)
            } else {
                height
            };
            *cell += (area - earlier) as f32;
            earlier = area;
        }
    }
}

#[cfg(test)]
mod tests;
