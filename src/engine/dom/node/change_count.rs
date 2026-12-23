//! Counts the changes to every document of this thread.
//!
//! Script keeps what it read from a document until the count moves. It reads the count from
//! memory, which takes far less than a native call to ask whether anything changed.
use std::cell::Cell;

thread_local! {
    // Never freed: array buffers of the script engine may outlive this thread's other values.
    static CHANGES: &'static Cell<u32> = Box::leak(Box::default());
}

/// Moves with every document change. Only equality means anything: the count wraps.
pub(crate) fn change_count() -> &'static Cell<u32> {
    CHANGES.with(|changes| *changes)
}

pub(super) fn count_change() {
    let changes = change_count();
    changes.set(changes.get().wrapping_add(1));
}
