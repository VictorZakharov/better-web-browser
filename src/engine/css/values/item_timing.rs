//! The times and easing of one item in a `transition` or `animation` shorthand.
use super::calculated_easing::EasingValue;
use super::calculated_times::{CalculatedTimes, TimeValue};

#[derive(Default)]
pub(super) struct ItemTiming {
    duration: Option<TimeValue>,
    delay: Option<TimeValue>,
    easing: Option<EasingValue>,
}

impl ItemTiming {
    /// Whether the component belongs here: a time, or the first easing. `None` when it makes
    /// the shorthand invalid.
    pub(super) fn add(&mut self, component: &str) -> Option<bool> {
        if let Some(seconds) = TimeValue::parse(component, true) {
            if self.duration.is_none() {
                self.duration = Some(TimeValue::parse(component, false)?);
            } else if self.delay.is_none() {
                self.delay = Some(seconds);
            } else {
                return None;
            }
            return Some(true);
        }
        if self.easing.is_some() {
            return Some(false);
        }
        self.easing = EasingValue::parse(component);
        Some(self.easing.is_some())
    }

    pub(super) fn append_times(
        &mut self,
        durations: &mut Vec<f32>,
        delays: &mut Vec<f32>,
        calculated: &mut CalculatedTimes,
    ) {
        let zero = || TimeValue::Fixed(0.0);
        let duration = self.duration.take().unwrap_or_else(zero);
        duration.append(durations, &mut calculated.durations);
        let delay = self.delay.take().unwrap_or_else(zero);
        delay.append(delays, &mut calculated.delays);
    }

    pub(super) fn easing(self) -> EasingValue {
        self.easing
            .unwrap_or_else(|| EasingValue::Fixed("ease".into()))
    }
}
