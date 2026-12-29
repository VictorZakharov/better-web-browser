//! CSS Flexbox 9.7: distribute free space, freeze violations, then redistribute.

#[derive(Clone, Copy)]
pub(super) struct FlexibleSize {
    pub base: f32,
    /// The part of `base` that is not margin, border or padding.
    pub inner_base: f32,
    pub minimum: f32,
    pub maximum: f32,
    pub grow: f32,
    pub shrink: f32,
}

impl FlexibleSize {
    fn clamp(self, value: f32) -> f32 {
        value.min(self.maximum).max(self.minimum).max(0.0)
    }
}

pub(super) fn resolve(items: &[FlexibleSize], available: Option<f32>) -> Vec<f32> {
    let hypothetical: Vec<_> = items.iter().map(|item| item.clamp(item.base)).collect();
    let Some(available) = available else {
        return hypothetical;
    };
    let mut line = FlexibleLine {
        items,
        available,
        growing: hypothetical.iter().sum::<f32>() < available,
        targets: items.iter().map(|item| item.base).collect(),
        frozen: vec![false; items.len()],
    };
    line.freeze_inflexible(&hypothetical);
    let initial = line.remaining();
    // Each pass freezes at least one item, even when roundoff makes violations cancel.
    for _ in 0..items.len() {
        if line.frozen.iter().all(|fixed| *fixed) {
            break;
        }
        let mut free = line.remaining();
        let sum = line.sum_unfrozen(|item| line.factor(item));
        if sum < 1.0 && (initial * sum).abs() < free.abs() {
            free = initial * sum;
        }
        line.distribute(free);
    }
    line.targets
}

/// The items of one line while their final sizes are being found.
struct FlexibleLine<'a> {
    items: &'a [FlexibleSize],
    available: f32,
    growing: bool,
    targets: Vec<f32>,
    frozen: Vec<bool>,
}

impl FlexibleLine<'_> {
    fn factor(&self, item: &FlexibleSize) -> f32 {
        if self.growing { item.grow } else { item.shrink }
    }

    /// An item's share of the free space: shrinking is also proportional to its inner base size.
    fn weight(&self, item: &FlexibleSize) -> f32 {
        if self.growing {
            item.grow
        } else {
            item.shrink * item.inner_base
        }
    }

    fn freeze_inflexible(&mut self, hypothetical: &[f32]) {
        for (index, (item, size)) in self.items.iter().zip(hypothetical).enumerate() {
            let violates = if self.growing {
                item.base > *size
            } else {
                item.base < *size
            };
            if self.factor(item) == 0.0 || violates {
                self.frozen[index] = true;
                self.targets[index] = *size;
            }
        }
    }

    fn remaining(&self) -> f32 {
        let used = |(index, item): (usize, &FlexibleSize)| {
            if self.frozen[index] {
                self.targets[index]
            } else {
                item.base
            }
        };
        self.available - self.items.iter().enumerate().map(used).sum::<f32>()
    }

    fn sum_unfrozen(&self, value: impl Fn(&FlexibleSize) -> f32) -> f32 {
        self.items
            .iter()
            .zip(&self.frozen)
            .filter(|(_, fixed)| !**fixed)
            .map(|(item, _)| value(item))
            .sum()
    }

    /// Spreads `free` over the unfrozen items, then freezes those that hit a limit.
    fn distribute(&mut self, free: f32) {
        let weight = self.sum_unfrozen(|item| self.weight(item));
        let mut violations = vec![0.0; self.items.len()];
        for (index, item) in self.items.iter().enumerate() {
            if self.frozen[index] {
                continue;
            }
            let share = if weight > 0.0 {
                free * self.weight(item) / weight
            } else {
                0.0
            };
            let tentative = item.base + share;
            self.targets[index] = item.clamp(tentative);
            violations[index] = self.targets[index] - tentative;
        }
        let total: f32 = violations.iter().sum();
        for (frozen, violation) in self.frozen.iter_mut().zip(violations) {
            if total.abs() < 0.001
                || (total > 0.0 && violation > 0.0)
                || (total < 0.0 && violation < 0.0)
            {
                *frozen = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn size(base: f32) -> FlexibleSize {
        FlexibleSize {
            base,
            inner_base: base,
            minimum: 0.0,
            maximum: f32::INFINITY,
            grow: 1.0,
            shrink: 1.0,
        }
    }
    #[test]
    fn redistributes_after_maximum_or_minimum_violation() {
        let mut first = size(100.0);
        first.maximum = 120.0;
        assert_eq!(resolve(&[first, size(100.0)], Some(400.0)), [120.0, 280.0]);
        first.maximum = f32::INFINITY;
        first.minimum = 90.0;
        assert_eq!(resolve(&[first, size(100.0)], Some(120.0)), [90.0, 30.0]);
    }
    #[test]
    fn fractional_grow_can_leave_free_space_for_alignment() {
        let mut first = size(100.0);
        first.grow = 0.25;
        assert_eq!(resolve(&[first, first], Some(400.0)), [150.0, 150.0]);
    }
    #[test]
    fn indefinite_size_does_not_distribute_or_resolve_percentages() {
        assert_eq!(resolve(&[size(20.0), size(30.0)], None), [20.0, 30.0]);
    }
}
