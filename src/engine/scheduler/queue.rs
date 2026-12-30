//! Which queued task runs next.
use super::*;

/// How many source buffer tasks may run before a task that has waited longer. They are short; an
/// append takes about four of them and often holds only 21 ms of sound.
pub(crate) const MAX_BUFFER_TASKS_AHEAD: usize = 64;

#[derive(Debug)]
pub(super) struct QueuedTask<T> {
    pub(super) due: Duration,
    pub(super) sequence: u64,
    pub(super) handle: TaskHandle,
    pub(super) source: TaskSource,
    pub(super) repeat_interval: Option<Duration>,
    pub(super) payload: T,
}

impl<T> PartialEq for QueuedTask<T> {
    fn eq(&self, other: &Self) -> bool {
        self.due == other.due && self.sequence == other.sequence
    }
}

impl<T> Eq for QueuedTask<T> {}

impl<T> PartialOrd for QueuedTask<T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<T> Ord for QueuedTask<T> {
    fn cmp(&self, other: &Self) -> Ordering {
        // BinaryHeap pops its greatest item, so reverse both comparisons. Sequence numbers are
        // unique, making this ordering consistent with PartialEq without inspecting the payload.
        other
            .due
            .cmp(&self.due)
            .then_with(|| other.sequence.cmp(&self.sequence))
    }
}

/// Tasks in order of due time and arrival. Ready source buffer tasks go before other ready tasks:
/// a player appends its next data only after the tasks of the last append, so behind the seconds
/// of work that a page can queue while it starts, playback would run out of data. HTML lets a
/// browser choose the source to serve next, as long as each source keeps its order. Events of the
/// media element keep their place, since pages count on it relative to their timers.
/// <https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model>
#[derive(Debug)]
pub(super) struct TaskQueue<T> {
    buffers: BinaryHeap<QueuedTask<T>>,
    others: BinaryHeap<QueuedTask<T>>,
    /// Source buffer tasks in a row that went before a task which had waited longer.
    buffers_ahead: usize,
}

impl<T> TaskQueue<T> {
    pub(super) fn new() -> Self {
        Self {
            buffers: BinaryHeap::new(),
            others: BinaryHeap::new(),
            buffers_ahead: 0,
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::new();
    }

    pub(super) fn push(&mut self, task: QueuedTask<T>) {
        match task.source {
            TaskSource::SourceBuffer => self.buffers.push(task),
            _ => self.others.push(task),
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &QueuedTask<T>> {
        self.buffers.iter().chain(&self.others)
    }

    pub(super) fn discard_front(&mut self, cancelled: impl Fn(TaskHandle) -> bool) {
        for tasks in [&mut self.buffers, &mut self.others] {
            while tasks.peek().is_some_and(|task| cancelled(task.handle)) {
                tasks.pop();
            }
        }
    }

    pub(super) fn next_due(&self) -> Option<Duration> {
        let fronts = [self.buffers.peek(), self.others.peek()];
        fronts.into_iter().flatten().map(|task| task.due).min()
    }

    /// The task to run at `now`, if one is due.
    pub(super) fn ready(&self, now: Duration) -> Option<&QueuedTask<T>> {
        let buffer = self.buffers.peek().filter(|task| task.due <= now);
        let other = self.others.peek().filter(|task| task.due <= now);
        match (buffer, other) {
            (Some(buffer), Some(other)) if self.buffers_ahead >= MAX_BUFFER_TASKS_AHEAD => {
                Some(buffer.max(other))
            }
            (buffer, other) => buffer.or(other),
        }
    }

    pub(super) fn pop_ready(&mut self, now: Duration) -> Option<QueuedTask<T>> {
        let ready = self.ready(now)?;
        if ready.source != TaskSource::SourceBuffer {
            self.buffers_ahead = 0;
            return self.others.pop();
        }
        let passes = self.others.peek().is_some_and(|other| other > ready);
        self.buffers_ahead = if passes { self.buffers_ahead + 1 } else { 0 };
        self.buffers.pop()
    }
}
