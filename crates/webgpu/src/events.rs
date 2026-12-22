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

    /// Compiler output for the page's console. It shares the uncaptured errors'
    /// allowance, because a page can produce it just as quickly.
    pub(crate) fn log(&self, message: &str) {
        let mut mailbox = self.lock();
        if mailbox.uncaptured < MAX_UNCAPTURED {
            mailbox.uncaptured += 1;
            mailbox.events.push_back(Event {
                json: json!({"event": "log", "message": bounded(message)}).to_string(),
                bytes: None,
            });
        }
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
    let message = without_paths(message);
    let message = message.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    message.chars().take(MAX_MESSAGE_CHARS).collect()
}

/// FXC names a shader by this process's working directory and, for unlabeled
/// shaders, a heap address. A page must see neither, so `C:\dir\Name(1,2)`
/// becomes `HLSL(1,2)`.
fn without_paths(message: &str) -> String {
    if !message.contains("FXC") {
        return message.to_owned();
    }
    let mut result = String::with_capacity(message.len());
    for line in message.split_inclusive('\n') {
        let start = line.find(":\\").map(|colon| colon.saturating_sub(1));
        let start = start
            .filter(|&at| line.is_char_boundary(at))
            .or_else(|| line.find("\\\\"));
        let mut position = line
            .match_indices('(')
            .map(|(at, _)| at)
            .filter(|&at| line[at + 1..].starts_with(|c: char| c.is_ascii_digit()));
        let Some(start) = start else {
            result.push_str(line);
            continue;
        };
        result.push_str(&line[..start]);
        result.push_str("HLSL");
        let end = position.rfind(|&at| at > start);
        result.push_str(end.map_or("\n", |at| &line[at..]));
    }
    result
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

    #[test]
    fn compiler_errors_hide_local_paths_and_addresses() {
        let native = "In a pipeline\n  FXC D3DCompile error (0x80004005): C:\\Users\\me\\Shader@0x0000027E92B15A00(59,5-49): error X3500: array\nC:\\Users\\me\\Shader@0x0000027E92B15A00(60,5): warning\n\0";
        assert_eq!(
            bounded(native),
            "In a pipeline\n  FXC D3DCompile error (0x80004005): HLSL(59,5-49): error X3500: array\nHLSL(60,5): warning"
        );
        let network = "FXC failed: \\\\server\\share\\Shader";
        assert_eq!(bounded(network), "FXC failed: HLSL");
        assert_eq!(bounded("label C:\\kept"), "label C:\\kept");
    }
}
