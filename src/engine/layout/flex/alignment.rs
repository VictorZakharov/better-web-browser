//! Free space on both axes of a flex line, for rows and columns alike.
use super::super::*;

/// How a line's free main-axis space is spread over its items.
pub(super) struct MainSpacing {
    pub(super) offset: f32,
    pub(super) extra_gap: f32,
    /// What each automatic margin takes; with any, `justify-content` has nothing to spread.
    pub(super) auto_margin: f32,
}

impl MainSpacing {
    pub(super) fn new(
        style: &ComputedStyle,
        free: f32,
        auto_margins: usize,
        item_count: usize,
    ) -> Self {
        if auto_margins > 0 {
            return Self {
                offset: 0.0,
                extra_gap: 0.0,
                auto_margin: free / auto_margins as f32,
            };
        }
        let reverse = style.flex_direction.is_reverse();
        let (offset, extra_gap) = match style.justify_content {
            JustifyContent::Start if reverse => (free, 0.0),
            JustifyContent::End if !reverse => (free, 0.0),
            JustifyContent::Center => (free / 2.0, 0.0),
            JustifyContent::SpaceBetween if item_count > 1 => (0.0, free / (item_count - 1) as f32),
            JustifyContent::SpaceAround => {
                let share = free / item_count as f32;
                (share / 2.0, share)
            }
            JustifyContent::SpaceEvenly => {
                let share = free / (item_count + 1) as f32;
                (share, share)
            }
            _ => (0.0, 0.0),
        };
        Self {
            offset,
            extra_gap,
            auto_margin: 0.0,
        }
    }
}

/// An item's cross-axis offset in a line with `free` space around it. Automatic margins share
/// only positive free space, and leave none for the alignment.
pub(super) fn cross_offset(
    auto_start: bool,
    auto_end: bool,
    alignment: AlignItems,
    free: f32,
) -> f32 {
    match (auto_start, auto_end) {
        (true, true) => free.max(0.0) / 2.0,
        (true, false) => free.max(0.0),
        (false, true) => 0.0,
        (false, false) => match alignment {
            AlignItems::Center => free / 2.0,
            AlignItems::End => free,
            AlignItems::Stretch | AlignItems::Start => 0.0,
        },
    }
}
