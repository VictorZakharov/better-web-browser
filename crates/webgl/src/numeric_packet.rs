//! Closed numeric records, fully admitted before any native command executes.
//! The operation table is shared with the trusted Window/Worker bootstrap.
use super::{Command, MAX_NUMERIC_VALUES};
use smallvec::SmallVec;
use std::sync::OnceLock;

pub(crate) const MAX_PACKET_COMMANDS: usize = 128;
const HEADER_VALUES: usize = 4;
pub const MAX_PACKET_VALUES: usize = MAX_PACKET_COMMANDS * (HEADER_VALUES + MAX_NUMERIC_VALUES);

pub(crate) fn operations() -> &'static [String] {
    static TABLE: OnceLock<Vec<String>> = OnceLock::new();
    TABLE.get_or_init(|| {
        serde_json::from_str(include_str!("numeric_packet/operations.json"))
            .expect("checked-in numeric operation table is valid JSON")
    })
}

fn unsigned(value: f64, maximum: u32) -> Option<u32> {
    (value.is_finite() && value >= 0. && value <= maximum as f64 && value.fract() == 0.)
        .then_some(value as u32)
}

/// A packet found well formed. It stays packed until the native owner runs it, so the page
/// pays for one copy and one pass over the numbers however many commands there are.
pub struct Packet {
    values: Vec<f64>,
    contexts: SmallVec<[u32; 2]>,
    commands: usize,
}

/// Two counts bounded by `MAX_NUMERIC_VALUES`, as `Packet::admit` checked.
fn counts(header: &[f64]) -> (usize, usize) {
    (header[2] as usize, header[3] as usize)
}

/// The context of the command at `cursor`, and where the next one starts.
fn admit_command(values: &[f64], cursor: usize) -> Option<(u32, usize)> {
    let header = values.get(cursor..cursor + HEADER_VALUES)?;
    if unsigned(header[0], u32::MAX)? as usize >= operations().len() {
        return None;
    }
    let id = unsigned(header[1], u32::MAX).filter(|id| *id != 0)?;
    unsigned(header[2], MAX_NUMERIC_VALUES as u32)?;
    unsigned(header[3], MAX_NUMERIC_VALUES as u32)?;
    let (integers, floats) = counts(header);
    if integers + floats > MAX_NUMERIC_VALUES {
        return None;
    }
    let start = cursor + HEADER_VALUES;
    let end = start + integers + floats;
    let exact = values.get(start..end)?[..integers].iter().all(|value| {
        value.is_finite() && value.abs() <= 9_007_199_254_740_991. && value.fract() == 0.
    });
    exact.then_some((id, end))
}

impl Packet {
    pub fn admit(values: Vec<f64>) -> Option<Self> {
        if values.is_empty() || values.len() > MAX_PACKET_VALUES {
            return None;
        }
        let mut contexts = SmallVec::new();
        let (mut commands, mut cursor) = (0, 0);
        while cursor < values.len() {
            if commands >= MAX_PACKET_COMMANDS {
                return None;
            }
            let (id, end) = admit_command(&values, cursor)?;
            if !contexts.contains(&id) {
                contexts.push(id);
            }
            commands += 1;
            cursor = end;
        }
        Some(Self {
            values,
            contexts,
            commands,
        })
    }

    pub(crate) fn contexts(&self) -> &[u32] {
        &self.contexts
    }

    pub(crate) fn len(&self) -> usize {
        self.commands
    }

    /// Hand each command to `run` in order, in one reused record.
    pub(crate) fn run(&self, command: &mut Command, mut run: impl FnMut(u32, &Command)) {
        let mut rest = &self.values[..];
        command.text.clear();
        while let Some((header, tail)) = rest.split_at_checked(HEADER_VALUES) {
            let (integers, floats) = counts(header);
            let (arguments, tail) = tail.split_at(integers + floats);
            let op = &operations()[header[0] as usize];
            if command.op != *op {
                command.op.clone_from(op);
            }
            command.i.clear();
            command
                .i
                .extend(arguments[..integers].iter().map(|&value| value as i64));
            command.f.clear();
            command.f.extend_from_slice(&arguments[integers..]);
            run(header[1] as u32, command);
            rest = tail;
        }
    }
}

#[cfg(test)]
mod tests;
