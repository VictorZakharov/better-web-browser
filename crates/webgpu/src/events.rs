//! Results travelling from the owner thread back to its JavaScript realm.
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use wgpu_types::error::Error;

/// Errors beyond this count are dropped until the realm drains the mailbox.
/// WebGPU permits omitting uncaptured errors; an unbounded queue is a page-made
/// memory leak. <https://gpuweb.github.io/gpuweb/#eventdef-gpudevice-uncapturederror>
const MAX_UNCAPTURED: usize = 256;
const MAX_MESSAGE_CHARS: usize = 8 * 1024;

#[derive(Debug)]
pub struct Event {
    pub json: String,
    pub bytes: Option<Vec<u8>>,
}

#[derive(Default)]
struct Mailbox {
    events: VecDeque<Event>,
    uncaptured: usize,
}

#[derive(Clone, Default)]
pub(crate) struct Events(Arc<Mutex<Mailbox>>);

impl Events {
    fn lock(&self) -> std::sync::MutexGuard<'_, Mailbox> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn push(&self, value: Value) {
        self.push_with(value, None);
    }

    pub(crate) fn push_with(&self, value: Value, bytes: Option<Vec<u8>>) {
        self.lock().events.push_back(Event {
            json: value.to_string(),
            bytes,
        });
    }

    pub(crate) fn resolve(&self, request: u64, value: Value) {
        self.push(json!({"event": "resolve", "request": request, "value": value}));
    }

    pub(crate) fn reject(&self, request: u64, name: &str, message: &str) {
        self.push(json!({"event": "reject", "request": request, "name": name,
            "message": bounded(message)}));
    }

    pub(crate) fn uncaptured(&self, device: u64, error: &Error) {
        let mut mailbox = self.lock();
        if mailbox.uncaptured >= MAX_UNCAPTURED {
            return;
        }
        mailbox.uncaptured += 1;
        mailbox.events.push_back(Event {
            json: json!({"event": "error", "device": device, "error": describe(error)}).to_string(),
            bytes: None,
        });
    }

    /// The bindings violated the private protocol. Report it once per message
    /// to the console; author code cannot reach this path through the API.
    pub(crate) fn protocol(&self, message: &str) {
        self.push(json!({"event": "protocol", "message": bounded(message)}));
    }

    pub(crate) fn drain(&self) -> Vec<Event> {
        let mut mailbox = self.lock();
        mailbox.uncaptured = 0;
        mailbox.events.drain(..).collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.lock().events.is_empty()
    }
}

pub(crate) fn describe(error: &Error) -> Value {
    let (kind, message) = match error {
        Error::OutOfMemory { .. } => ("out-of-memory", "Out of memory".to_owned()),
        Error::Validation { description, .. } => ("validation", bounded(description)),
        Error::Internal { description, .. } => ("internal", bounded(description)),
    };
    json!({"type": kind, "message": message})
}

fn bounded(message: &str) -> String {
    message.trim().chars().take(MAX_MESSAGE_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_cannot_grow_the_mailbox_with_uncaptured_errors() {
        let events = Events::default();
        let error = Error::Validation {
            source: "bad".into(),
            description: "x".repeat(MAX_MESSAGE_CHARS * 2),
        };
        for _ in 0..MAX_UNCAPTURED + 10 {
            events.uncaptured(1, &error);
        }
        events.resolve(4, Value::Null);
        let drained = events.drain();
        assert_eq!(drained.len(), MAX_UNCAPTURED + 1);
        assert!(drained[0].json.len() < MAX_MESSAGE_CHARS + 128);
        events.uncaptured(1, &error);
        assert_eq!(events.drain().len(), 1);
    }
}
