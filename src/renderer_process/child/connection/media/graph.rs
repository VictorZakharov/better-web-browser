use super::*;
use crate::media_protocol::{GraphPcmFormat, GraphPcmHealth, GraphPcmStatus};
use std::time::{Duration, Instant};

// Three waiting chunks plus at most one chunk retrying after worker backpressure.
const MAX_PENDING_GRAPH_CHUNKS: usize = 3;
const GRAPH_PCM_STALL_TIMEOUT: Duration = Duration::from_secs(5);

enum GraphCommand {
    Queue {
        document_id: u64,
        context_id: u64,
        generation: u64,
        format: GraphPcmFormat,
        pcm: Vec<u8>,
    },
    Wake,
}

#[derive(Clone)]
pub(super) struct GraphPcmPump {
    inner: Arc<GraphControl>,
}

pub(super) struct GraphControl {
    commands: mpsc::SyncSender<GraphCommand>,
    state: Arc<Mutex<GraphState>>,
    fault: Arc<Mutex<Option<String>>>,
}

impl std::ops::Deref for GraphPcmPump {
    type Target = GraphControl;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

#[derive(Clone, Copy)]
struct GraphState {
    document_id: u64,
    context_id: u64,
    last_context_id: u64,
    generation: u64,
    worker_generation_seen: u64,
    worker_accepted_generation: u64,
    health: GraphPcmHealth,
    health_observed: Instant,
    sample_rate: u32,
}

impl GraphState {
    /// Whether PCM of this context may be queued: it is the open one, or newer than any before.
    fn admits(&self, document_id: u64, context_id: u64) -> bool {
        if document_id == 0
            || context_id == 0
            || self.generation == 0
            || self.document_id != document_id
        {
            return false;
        }
        if self.context_id == 0 {
            context_id > self.last_context_id
        } else {
            self.context_id == context_id
        }
    }

    fn advance(&mut self) {
        // Zero disables admission rather than allowing a wrapped epoch to reuse stale commands.
        self.generation = self.generation.checked_add(1).unwrap_or(0);
        self.health = GraphPcmHealth::default();
        self.health_observed = Instant::now();
    }
}

impl GraphPcmPump {
    fn health(&self, document_id: u64, context_id: u64) -> Option<GraphPcmHealth> {
        let state = self.state.lock().ok()?;
        if state.document_id != document_id || state.context_id != context_id {
            return None;
        }
        Some(clock::extrapolate(
            state.health,
            state.sample_rate,
            state.health_observed.elapsed(),
        ))
    }

    fn new(
        client: Arc<Mutex<crate::media_process::MediaClient>>,
        document_id: u64,
    ) -> Result<Self, String> {
        let (commands, receiver) = mpsc::sync_channel(MAX_PENDING_GRAPH_CHUNKS);
        let state = Arc::new(Mutex::new(GraphState {
            document_id,
            context_id: 0,
            last_context_id: 0,
            generation: 1,
            worker_generation_seen: 0,
            worker_accepted_generation: 0,
            health: GraphPcmHealth::default(),
            health_observed: Instant::now(),
            sample_rate: 0,
        }));
        let fault = Arc::new(Mutex::new(None));
        let thread_state = Arc::clone(&state);
        let thread_fault = Arc::clone(&fault);
        std::thread::Builder::new()
            .name("breeze-renderer-graph-pcm".into())
            .spawn(move || worker::run(client, receiver, thread_state, thread_fault))
            .map_err(|error| format!("start graph PCM transport: {error}"))?;
        Ok(Self {
            inner: Arc::new(GraphControl {
                commands,
                state,
                fault,
            }),
        })
    }

    fn activate(&self, document_id: u64) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        state.advance();
        state.document_id = document_id;
        state.context_id = 0;
        state.last_context_id = 0;
        if let Ok(mut fault) = self.fault.lock() {
            *fault = None;
        }
        drop(state);
        let _ = self.commands.try_send(GraphCommand::Wake);
    }

    fn retire(&self, document_id: u64) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if state.document_id == document_id {
            state.advance();
            state.document_id = 0;
            state.context_id = 0;
            drop(state);
            // A full queue already wakes the thread; it will discard stale chunks before closing.
            let _ = self.commands.try_send(GraphCommand::Wake);
        }
    }

    fn close(&self, document_id: u64, context_id: u64) -> Option<u64> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if context_id == 0 || state.document_id != document_id || state.context_id != context_id {
            return None;
        }
        state.advance();
        state.context_id = 0;
        let ticket = state.generation;
        drop(state);
        let _ = self.commands.try_send(GraphCommand::Wake);
        Some(ticket)
    }

    fn close_completed(&self, ticket: u64) -> bool {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        ticket != 0 && state.worker_generation_seen >= ticket
    }

    fn first_chunk_status(&self, document_id: u64, context_id: u64) -> Result<Option<()>, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "graph PCM state lock was poisoned")?;
        if state.document_id != document_id || state.context_id != context_id {
            return Err("graph PCM stream was retired before output started".into());
        }
        self.check_fault()?;
        Ok((state.worker_accepted_generation == state.generation).then_some(()))
    }

    fn try_queue(
        &self,
        document_id: u64,
        context_id: u64,
        format: GraphPcmFormat,
        pcm: Vec<u8>,
    ) -> Result<bool, String> {
        format
            .validate(pcm.len())
            .map_err(|error| error.to_string())?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| "graph PCM state lock was poisoned")?;
        if !state.admits(document_id, context_id) {
            return Ok(false);
        }
        let first_chunk = state.context_id == 0;
        self.check_fault()?;
        match self.commands.try_send(GraphCommand::Queue {
            document_id,
            context_id,
            generation: state.generation,
            format,
            pcm,
        }) {
            Ok(()) => {
                if first_chunk {
                    state.context_id = context_id;
                    state.last_context_id = context_id;
                }
                Ok(true)
            }
            Err(mpsc::TrySendError::Full(_)) => Ok(false),
            Err(mpsc::TrySendError::Disconnected(_)) => {
                Err("graph PCM transport disconnected".into())
            }
        }
    }

    fn check_fault(&self) -> Result<(), String> {
        match self
            .fault
            .lock()
            .map_err(|_| "graph PCM status lock was poisoned")?
            .as_ref()
        {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }
}

impl Drop for GraphControl {
    fn drop(&mut self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        state.advance();
        state.document_id = 0;
        state.context_id = 0;
        drop(state);
        let _ = self.commands.try_send(GraphCommand::Wake);
    }
}

fn retry_backpressure(
    mut submit: impl FnMut() -> Result<GraphPcmStatus, String>,
    mut still_current: impl FnMut() -> bool,
    mut wait: impl FnMut(),
    timeout: Duration,
) -> Result<Option<GraphPcmStatus>, String> {
    let started = Instant::now();
    while still_current() {
        match submit()? {
            GraphPcmStatus::Backpressure if started.elapsed() < timeout => wait(),
            GraphPcmStatus::Backpressure => {
                return Err("graph PCM output remained backpressured".into());
            }
            status => return Ok(Some(status)),
        }
    }
    Ok(None)
}

fn with_client<T>(
    client: &Arc<Mutex<crate::media_process::MediaClient>>,
    operation: impl FnOnce(&mut crate::media_process::MediaClient) -> Result<T, String>,
) -> Result<T, String> {
    let mut client = client
        .lock()
        .map_err(|_| "contained media client lock was poisoned")?;
    operation(&mut client)
}

fn record_fault_if_current(
    state: &Mutex<GraphState>,
    fault: &Mutex<Option<String>>,
    document_id: u64,
    context_id: u64,
    generation: u64,
    error: String,
) {
    let current = state.lock().unwrap_or_else(|poison| poison.into_inner());
    if current.document_id == document_id
        && current.context_id == context_id
        && current.generation == generation
        && let Ok(mut slot) = fault.lock()
    {
        *slot = Some(error);
    }
}

mod clock;
mod connection;
mod render_output;
mod worker;

#[cfg(test)]
mod tests;
