//! What a cascade read besides its rules, its element and what every child inherits.
//!
//! A style that used no viewport unit survives a window resize, and one that referred to no changed
//! custom property survives a change of the root's variables. Both are common: interfaces set one
//! scale on the root element, and few declarations use it.
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Custom properties with the values they had, or `None` for absent ones.
pub(in crate::engine::css) type ReadVariables = Rc<[(String, Option<String>)]>;

#[derive(Debug, Default)]
pub(in crate::engine::css) struct StyleReads {
    pub(super) viewport: bool,
    /// Took a parent's value through `inherit`, which also reaches properties that children do
    /// not inherit on their own.
    pub(super) parent: bool,
    /// Declares custom properties itself, or read more of them than were listed.
    any_variable: bool,
    variables: Vec<ReadVariables>,
}

impl StyleReads {
    /// Whether every custom property that was read has the same value in `variables`.
    pub(in crate::engine::css) fn hold_for(&self, variables: &HashMap<String, String>) -> bool {
        !self.any_variable
            && self.variables.iter().all(|read| {
                read.iter()
                    .all(|(name, value)| variables.get(name) == value.as_ref())
            })
    }
}

thread_local! {
    static READS: RefCell<Option<StyleReads>> = const { RefCell::new(None) };
}

/// Runs one cascade and returns what it read.
pub(in crate::engine::css) fn record<R>(cascade: impl FnOnce() -> R) -> (R, StyleReads) {
    let outer = READS.replace(Some(StyleReads::default()));
    let result = cascade();
    let reads = READS.replace(outer).unwrap_or_default();
    (result, reads)
}

fn note(update: impl FnOnce(&mut StyleReads)) {
    READS.with_borrow_mut(|reads| {
        if let Some(reads) = reads {
            update(reads);
        }
    });
}

pub(in crate::engine::css) fn note_viewport() {
    note(|reads| reads.viewport = true);
}

pub(in crate::engine::css) fn note_parent() {
    note(|reads| reads.parent = true);
}

pub(in crate::engine::css) fn note_variables(read: Option<&ReadVariables>) {
    note(|reads| match read {
        Some(read) if read.is_empty() => {}
        Some(read) => reads.variables.push(Rc::clone(read)),
        None => reads.any_variable = true,
    });
}
