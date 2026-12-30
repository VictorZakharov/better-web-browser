//! Threads for shared and service workers, which the browser starts and stops.
//!
//! They run like dedicated workers, in a hidden document that exists only to hold them. Their
//! messages go straight to the browser, without waiting for that document's next turn.

use super::*;
use crate::renderer_process::child::connection::SharedWriter;
use crate::renderer_protocol::{RendererMessage, WORKER_THREAD_TARGET};
use serde::Deserialize;
use serde_json::json;

/// Tells the browser that a worker left network or storage work with the hidden document.
const WAKE: &str = r#"{"type":"wake"}"#;

#[derive(Clone)]
pub(super) struct WorkerService {
    /// The worker's description for its own scope, as JSON.
    pub(super) info: String,
    source: u32,
    document: DocumentId,
    writer: SharedWriter,
    /// A service worker whose script fails while it starts cannot be used. Later errors, and all
    /// errors of a shared worker, are only reported.
    startup_errors_end: Arc<AtomicBool>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Control {
    #[serde(rename_all = "camelCase")]
    Start {
        url: String,
        name: String,
        module: bool,
        credentials: Credentials,
        secure: bool,
        info: serde_json::Value,
    },
    Terminate,
    #[serde(other)]
    Deliver,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Credentials {
    Omit,
    SameOrigin,
    Include,
}

impl WorkerService {
    pub(super) fn send(&self, messages: Vec<String>) {
        for payload in messages {
            let message = RendererMessage::WorkerServiceRequest(WorkerServiceRequest {
                document: self.document,
                source: self.source,
                client: Default::default(),
                payload,
            });
            // A closed connection ends this whole process, so nobody would hear of a failure.
            let _ = self.writer.send_renderer(&message);
        }
    }

    pub(super) fn wake_host(&self) {
        self.send(vec![WAKE.into()]);
    }

    pub(super) fn send_ended(&self, error: Option<&str>) {
        self.send(vec![json!({"type": "ended", "error": error}).to_string()]);
    }
}

impl WorkerConfig {
    /// A page's worker ends with its first error. One with many users reports it and goes on,
    /// because a script error there must not take the worker from its other pages.
    pub(super) fn ends_with(&self, outcome: &WorkerRuntimeOutcome) -> bool {
        let errors_end = self
            .service
            .as_ref()
            .is_none_or(|service| service.startup_errors_end.load(Ordering::Acquire));
        outcome.closed || (errors_end && !outcome.errors.is_empty())
    }

    pub(super) fn report_started(&self) {
        if let Some(service) = &self.service {
            service.startup_errors_end.store(false, Ordering::Release);
            service.send(vec![r#"{"type":"started"}"#.into()]);
        }
    }

    pub(super) fn report_ended(&self, error: Option<&String>) {
        if let Some(service) = &self.service {
            service.send_ended(error.map(String::as_str));
        }
    }

    pub(super) fn wake_host(&self) {
        if let Some(service) = &self.service {
            service.wake_host();
        }
    }
}

impl RendererWorkers {
    /// Handles one browser message for a worker thread.
    pub(in crate::renderer_process::child::document) fn service(
        &mut self,
        target: u32,
        payload: String,
        document_url: &str,
        connection: &mut ChildConnection,
        document: DocumentId,
    ) -> Result<(), String> {
        let id = target & !WORKER_THREAD_TARGET;
        let control =
            serde_json::from_str(&payload).map_err(|error| format!("worker message: {error}"))?;
        match control {
            Control::Deliver => {
                self.enqueue(id, WorkerCommand::Service(payload), connection, document)
            }
            Control::Terminate => self.retire_worker(id, None, connection, document),
            Control::Start {
                url,
                name,
                module,
                credentials,
                secure,
                info,
            } => {
                let (commands, receiver) = mailbox::Mailbox::new(self.mailbox_bytes.clone());
                let cancelled = Arc::new(AtomicBool::new(false));
                let execution = ScriptCancellation::default();
                spawn_worker(WorkerConfig {
                    id,
                    url,
                    kind: if module {
                        ScriptKind::Module
                    } else {
                        ScriptKind::Classic
                    },
                    name,
                    credentials: match credentials {
                        Credentials::Omit => CredentialsMode::Omit,
                        Credentials::SameOrigin => CredentialsMode::SameOrigin,
                        Credentials::Include => CredentialsMode::Include,
                    },
                    document_url: document_url.into(),
                    creator_secure_context: secure,
                    client: Default::default(),
                    worker_client: crate::fetch::RequestClient {
                        id: (1_u64 << 63) | u64::from(id),
                        opaque: false,
                    },
                    local_script: None,
                    network: self.network_sender.clone(),
                    events: self.event_sender.clone(),
                    commands: receiver,
                    cancelled: cancelled.clone(),
                    execution: execution.clone(),
                    execution_diagnostics: false,
                    service: Some(WorkerService {
                        startup_errors_end: Arc::new(AtomicBool::new(info["kind"] == "service")),
                        info: info.to_string(),
                        source: target,
                        document,
                        writer: connection.shared_writer(),
                    }),
                    answered: connection.answer_signal(),
                })?;
                self.handles.insert(
                    id,
                    WorkerHandle {
                        commands,
                        cancelled,
                        execution,
                    },
                );
                Ok(())
            }
        }
    }
}
