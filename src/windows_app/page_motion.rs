//! Samples the running effects of the presented page. The renderer sends each effect once, so
//! what moves on screen does not wait for script, style or layout in the page's process.
use better_web_browser::engine::display_list::item_bounds;
use better_web_browser::engine::{DisplayItem, RectF};
use std::time::Duration;

/// Shorter effects finish before a device started for them would pay off. The renderer's own
/// frames show those, as they do on a page the GPU cannot compose.
const WORTH_COMPOSING: Duration = Duration::from_millis(500);

/// A paint group that runs an effect or contains one that does.
struct Group {
    begin: usize,
    end: usize,
    /// The ink that does not move against this group's coordinate system.
    still: Option<RectF>,
    /// Earlier entries of the group list, directly inside this one.
    inner: Vec<usize>,
}

#[derive(Default)]
pub(super) struct PageMotion {
    /// Inner groups come before the groups that contain them.
    groups: Vec<Group>,
}

fn union(left: Option<RectF>, right: RectF) -> Option<RectF> {
    let Some(left) = left else {
        return Some(right);
    };
    let (x, y) = (left.x.min(right.x), left.y.min(right.y));
    Some(RectF {
        x,
        y,
        width: left.right().max(right.right()) - x,
        height: left.bottom().max(right.bottom()) - y,
    })
}

fn runs_effect(item: &DisplayItem) -> bool {
    matches!(
        item,
        DisplayItem::BeginTransform {
            motion: Some(_),
            ..
        } | DisplayItem::BeginOpacity { track: Some(_), .. }
    )
}

impl PageMotion {
    pub(super) fn rebuild(&mut self, items: &[DisplayItem]) {
        self.groups.clear();
        if !items.iter().any(runs_effect) {
            return;
        }
        let mut open: Vec<Group> = Vec::new();
        for (index, item) in items.iter().enumerate() {
            match item {
                DisplayItem::NodeBoundary { .. } | DisplayItem::PaintBoundary { .. } => {}
                DisplayItem::BeginClip { .. }
                | DisplayItem::BeginMask { .. }
                | DisplayItem::BeginCssMask { .. }
                | DisplayItem::BeginOpacity { .. }
                | DisplayItem::BeginTransform { .. } => open.push(Group {
                    begin: index,
                    end: index,
                    still: None,
                    inner: Vec::new(),
                }),
                DisplayItem::EndClip { .. }
                | DisplayItem::EndMask { .. }
                | DisplayItem::EndOpacity { .. }
                | DisplayItem::EndTransform { .. } => {
                    let Some(mut group) = open.pop() else {
                        self.groups.clear();
                        return;
                    };
                    group.end = index;
                    let bounds = item_bounds(&items[group.begin]);
                    let moves = runs_effect(&items[group.begin]) || !group.inner.is_empty();
                    if moves {
                        self.groups.push(group);
                    }
                    if let Some(outer) = open.last_mut() {
                        if moves {
                            outer.inner.push(self.groups.len() - 1);
                        } else {
                            outer.still = union(outer.still, bounds);
                        }
                    }
                }
                _ => {
                    if let Some(group) = open.last_mut() {
                        group.still = union(group.still, item_bounds(item));
                    }
                }
            }
        }
    }

    /// Whether an effect runs long enough from `now` to compose the page on the GPU for it.
    pub(super) fn is_worth_composing(&self, items: &[DisplayItem], now: i64) -> bool {
        self.is_running(items, now + WORTH_COMPOSING.as_micros() as i64)
    }

    /// Whether a frame after `now` can differ from the one at `now`.
    pub(super) fn is_running(&self, items: &[DisplayItem], now: i64) -> bool {
        self.groups
            .iter()
            .any(|group| match items.get(group.begin) {
                Some(DisplayItem::BeginTransform {
                    motion: Some(motion),
                    ..
                }) => motion.is_running(now),
                Some(DisplayItem::BeginOpacity {
                    track: Some(track), ..
                }) => track.timing.sample(now).running,
                _ => false,
            })
    }

    /// Moves the groups to `now`, and the bounds of everything around them.
    pub(super) fn apply(&self, items: &mut [DisplayItem], now: i64) {
        let mut outer_bounds = Vec::with_capacity(self.groups.len());
        for group in &self.groups {
            let content = group
                .inner
                .iter()
                .fold(group.still, |bounds, inner| {
                    union(bounds, outer_bounds[*inner])
                })
                .unwrap_or_default();
            let bounds = match &mut items[group.begin] {
                DisplayItem::BeginTransform {
                    bounds,
                    matrix,
                    motion,
                } => {
                    if let Some(motion) = motion {
                        *matrix = motion.sample(now);
                    }
                    *bounds = matrix.bounds(content);
                    *bounds
                }
                DisplayItem::BeginOpacity {
                    bounds,
                    opacity,
                    track,
                } => {
                    if let Some(sampled) = track.as_ref().and_then(|track| track.sample(now)) {
                        *opacity = sampled;
                    }
                    *bounds = content;
                    *bounds
                }
                // Clips and masks stay where they are and bound what moves inside them.
                item => item_bounds(item),
            };
            if let DisplayItem::EndTransform { bounds: end }
            | DisplayItem::EndOpacity { bounds: end } = &mut items[group.end]
            {
                *end = bounds;
            }
            outer_bounds.push(bounds);
        }
    }
}

#[cfg(test)]
mod tests;
