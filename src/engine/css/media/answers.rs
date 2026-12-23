//! The media queries a rule set was built from, with their answers.
//!
//! Which rules a stylesheet contributes depends on the environment only through these answers, so
//! a rule set serves every environment that gives the same ones. Resizing a window rarely crosses
//! a breakpoint.
use super::{MediaEnvironment, matches};
use std::cell::RefCell;

thread_local! {
    static RECORDED: RefCell<Option<MediaAnswers>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug, Default)]
pub(crate) struct MediaAnswers(Vec<(Box<str>, bool)>);

impl MediaAnswers {
    pub(crate) fn hold_in(&self, environment: MediaEnvironment) -> bool {
        self.0
            .iter()
            .all(|(query, answer)| matches(query, environment) == *answer)
    }

    fn add(&mut self, query: &str, answer: bool) {
        if !self.0.iter().any(|(known, _)| **known == *query) {
            self.0.push((query.into(), answer));
        }
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for (query, answer) in &other.0 {
            self.add(query, *answer);
        }
    }
}

/// Collects the answers given on this thread until it is finished or dropped.
pub(crate) struct Recording {
    outer: Option<MediaAnswers>,
}

impl Recording {
    pub(crate) fn start() -> Self {
        Self {
            outer: RECORDED.replace(Some(MediaAnswers::default())),
        }
    }

    pub(crate) fn finish(self) -> MediaAnswers {
        RECORDED.take().unwrap_or_default()
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        RECORDED.set(self.outer.take());
    }
}

pub(super) fn record(query: &str, answer: bool) {
    RECORDED.with_borrow_mut(|recorded| {
        if let Some(recorded) = recorded {
            recorded.add(query, answer);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::media_matches_for_environment;
    use super::*;

    fn wide(width: f32) -> MediaEnvironment {
        MediaEnvironment::new(width, 600.0, 1.0, false)
    }

    #[test]
    fn answers_hold_until_one_of_them_changes() {
        let recording = Recording::start();
        assert!(!media_matches_for_environment(
            "(max-width: 500px)",
            wide(800.0)
        ));
        assert!(media_matches_for_environment(
            "(min-height: 400px)",
            wide(800.0)
        ));
        let answers = recording.finish();
        assert!(answers.hold_in(wide(501.0)));
        assert!(!answers.hold_in(wide(500.0)));
        assert!(!answers.hold_in(MediaEnvironment::new(800.0, 300.0, 1.0, false)));
    }

    #[test]
    fn only_a_running_recording_collects() {
        let dropped = Recording::start();
        media_matches_for_environment("(max-width: 500px)", wide(800.0));
        drop(dropped);
        media_matches_for_environment("(max-width: 500px)", wide(800.0));
        assert!(Recording::start().finish().0.is_empty());
    }
}
