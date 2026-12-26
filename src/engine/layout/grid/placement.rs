//! Occupancy-aware row/column auto placement, without a grid-sized allocation.
//! https://drafts.csswg.org/css-grid-1/#auto-placement-algo
use super::*;

#[derive(Clone, Copy)]
struct Area {
    major: usize,
    major_end: usize,
    minor: usize,
    minor_end: usize,
}
impl Area {
    fn intersects(self, other: Self) -> bool {
        self.major < other.major_end
            && other.major < self.major_end
            && self.minor < other.minor_end
            && other.minor < self.minor_end
    }
}
struct Candidate {
    node: NodeRef,
    major: Option<usize>,
    minor: Option<usize>,
    major_span: usize,
    minor_span: usize,
}

impl Candidate {
    fn area(&self, major: usize, minor: usize) -> Area {
        let (major, major_end) = limits::clamp_area(major, major.saturating_add(self.major_span));
        let (minor, minor_end) = limits::clamp_area(minor, minor.saturating_add(self.minor_span));
        Area {
            major,
            major_end,
            minor,
            minor_end,
        }
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn grid_placements(
        &self,
        node: &NodeRef,
        columns: usize,
        rows: usize,
        style: &ComputedStyle,
        template: Option<&GridTemplateAreas>,
    ) -> Vec<GridItemPlacement> {
        let flow = style.grid_auto_flow;
        let candidates = self.grid_candidates(node, [columns, rows], flow.column, template);
        let minor_count = if flow.column { rows } else { columns };
        Placer::new(&candidates, minor_count, flow.dense)
            .place(&candidates)
            .into_iter()
            .zip(candidates)
            .map(|(bounds, item)| {
                let major = (bounds.major, bounds.major_end);
                let minor = (bounds.minor, bounds.minor_end);
                let ((column, column_end), (row, row_end)) = if flow.column {
                    (major, minor)
                } else {
                    (minor, major)
                };
                GridItemPlacement {
                    node: item.node,
                    column,
                    column_end,
                    row,
                    row_end,
                }
            })
            .collect()
    }

    /// The grid's items with the lines and spans their styles or named areas give them.
    fn grid_candidates(
        &self,
        node: &NodeRef,
        [columns, rows]: [usize; 2],
        column_flow: bool,
        template: Option<&GridTemplateAreas>,
    ) -> Vec<Candidate> {
        let mut candidates = Vec::new();
        for child in self.grid_item_nodes(node) {
            let style = self.styles.get(&child);
            if style.display == Display::None
                || matches!(style.position, Position::Absolute | Position::Fixed)
            {
                continue;
            }
            let area = style
                .grid_area_name
                .as_ref()
                .and_then(|name| template?.areas.get(name));
            let column = area.map_or_else(
                || GridLine::placement(style.grid_column_start, style.grid_column_end, columns),
                |area| (Some(area.column), area.column_end - area.column),
            );
            let row = area.map_or_else(
                || GridLine::placement(style.grid_row_start, style.grid_row_end, rows),
                |area| (Some(area.row), area.row_end - area.row),
            );
            let ((major, major_span), (minor, minor_span)) = if column_flow {
                (column, row)
            } else {
                (row, column)
            };
            candidates.push(Candidate {
                node: child,
                major: major.map(|v| v.min(MAX_GRID_TRACKS - 1)),
                minor: minor.map(|v| v.min(MAX_GRID_TRACKS - 1)),
                major_span,
                minor_span,
            });
        }
        candidates
    }
}

/// The occupied cells of a grid while its items are being placed.
struct Placer {
    minor_count: usize,
    dense: bool,
    occupied: Vec<Area>,
    placed: Vec<Option<Area>>,
}

impl Placer {
    fn new(items: &[Candidate], minor_count: usize, dense: bool) -> Self {
        let minor_count = items.iter().fold(minor_count.max(1), |count, item| {
            let end = item.minor.map_or(item.minor_span, |start| {
                start.saturating_add(item.minor_span)
            });
            count.max(end).min(MAX_GRID_TRACKS)
        });
        Self {
            minor_count,
            dense,
            occupied: Vec::new(),
            placed: vec![None; items.len()],
        }
    }

    fn place(mut self, items: &[Candidate]) -> Vec<Area> {
        // Explicit areas may overlap; every automatic item sees their occupied cells.
        for (index, item) in items.iter().enumerate() {
            if let (Some(major), Some(minor)) = (item.major, item.minor) {
                self.occupy(index, item.area(major, minor));
            }
        }
        self.place_locked(items);
        let mut cursor = Cursor::default();
        for (index, item) in items.iter().enumerate() {
            if self.placed[index].is_some() {
                continue;
            }
            if self.dense {
                cursor = Cursor::default();
            }
            cursor.enter(item);
            let bounds = self.next_free(item, &mut cursor);
            self.occupy(index, bounds);
        }
        self.placed
            .into_iter()
            .map(|bounds| bounds.unwrap())
            .collect()
    }

    fn occupy(&mut self, index: usize, bounds: Area) {
        self.occupied.push(bounds);
        self.placed[index] = Some(bounds);
    }

    fn hit(&self, bounds: Area) -> Option<Area> {
        self.occupied
            .iter()
            .find(|hit| hit.intersects(bounds))
            .copied()
    }

    /// Places the items whose major line is given and whose minor line is not.
    fn place_locked(&mut self, items: &[Candidate]) {
        let mut cursors = HashMap::<usize, usize>::new();
        for (index, item) in items.iter().enumerate() {
            let Some(major) = item.major.filter(|_| self.placed[index].is_none()) else {
                continue;
            };
            let mut minor = if self.dense {
                0
            } else {
                cursors.get(&major).copied().unwrap_or(0)
            };
            let mut bounds = item.area(major, minor);
            while let Some(hit) = self.hit(bounds)
                && minor < MAX_GRID_TRACKS - 1
            {
                minor = hit.minor_end.min(MAX_GRID_TRACKS - 1).max(minor + 1);
                bounds = item.area(major, minor);
            }
            self.minor_count = self.minor_count.max(bounds.minor_end);
            cursors.insert(major, bounds.minor_end);
            self.occupy(index, bounds);
        }
    }

    /// Moves `cursor` to the next area where `item` fits. The bounded grid cannot grow past its
    /// last major track; an item that finds no room there overlaps rather than spinning on a
    /// saturated cursor.
    fn next_free(&self, item: &Candidate, cursor: &mut Cursor) -> Area {
        loop {
            if item.minor.is_none()
                && cursor.minor.saturating_add(item.minor_span) > self.minor_count
            {
                cursor.minor = 0;
                cursor.next_major();
            }
            let bounds = item.area(cursor.major, cursor.minor);
            let Some(hit) = self.hit(bounds) else {
                return bounds;
            };
            if !cursor.step_past(hit, item.minor.is_some(), self.minor_count) {
                return bounds;
            }
        }
    }
}

/// Where automatic placement goes on.
#[derive(Default)]
struct Cursor {
    major: usize,
    minor: usize,
}

impl Cursor {
    fn next_major(&mut self) {
        self.major = self.major.saturating_add(1).min(MAX_GRID_TRACKS - 1);
    }

    /// Moves to the minor line of an item that has one, on the next major track if it is behind.
    fn enter(&mut self, item: &Candidate) {
        if let Some(minor) = item.minor {
            if minor < self.minor {
                self.next_major();
            }
            self.minor = minor;
        }
    }

    /// Moves past an occupied area. Returns false at the edge of the bounded grid.
    fn step_past(&mut self, hit: Area, fixed_minor: bool, minor_count: usize) -> bool {
        let last_major = MAX_GRID_TRACKS - 1;
        let at_edge = self.major == last_major;
        if at_edge && (fixed_minor || hit.minor_end >= minor_count) {
            return false;
        }
        if fixed_minor {
            self.major = hit.major_end.min(last_major).max(self.major + 1);
            return true;
        }
        if at_edge && self.minor >= minor_count.saturating_sub(1) {
            return false;
        }
        if hit.minor == 0 && hit.minor_end >= minor_count {
            self.major = hit
                .major_end
                .min(last_major)
                .max((self.major + 1).min(last_major));
            self.minor = 0;
        } else {
            self.minor = hit.minor_end.max(self.minor + 1);
        }
        true
    }
}

pub(super) fn extend_tracks(tracks: &mut Vec<GridTrack>, pattern: &[GridTrack], count: usize) {
    let original = tracks.len();
    for index in original..count.min(MAX_GRID_TRACKS) {
        tracks.push(if pattern.is_empty() {
            GridTrack::Auto
        } else {
            pattern[(index - original) % pattern.len()].clone()
        });
    }
}
