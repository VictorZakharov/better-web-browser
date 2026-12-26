//! Everything the browser knows about clients, registrations and workers. One lock guards it all,
//! and nothing here waits: sending only queues a message.

use super::super::renderer_fetch::RendererFetchClient;
use super::super::tabs::TabId;
use super::WorkerServices;
use super::fetch::FetchReply;
use super::host::Host;
use better_web_browser::renderer_process::WorkerServiceSink;
use better_web_browser::renderer_protocol::DocumentId;
use better_web_browser::service_worker::StoredScript;
use better_web_browser::winhttp::StreamingFetchResponse;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, mpsc};
use std::time::Instant;

/// Messages for a page that has not used `navigator.serviceWorker` yet.
const MAX_WAITING_MESSAGES: usize = 256;

/// A page, a frame or a worker, as its document and its number within it.
pub(super) type ClientKey = (TabId, DocumentId, u64);

pub(super) struct Client {
    pub(super) id: String,
    pub(super) key: ClientKey,
    pub(super) url: String,
    /// `None` for an opaque origin, which has no workers.
    pub(super) origin: Option<String>,
    pub(super) kind: ClientKind,
    pub(super) controller: Option<u32>,
    pub(super) sink: Option<WorkerServiceSink>,
    /// The page's `navigator.serviceWorker`, once it has one.
    pub(super) channel: Option<u32>,
    pub(super) waiting_messages: Vec<String>,
    pub(super) ready_requests: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ClientKind {
    Window,
    Frame,
    Worker,
    SharedWorker,
}

impl Client {
    pub(super) fn describe(&self, visible: bool) -> Value {
        let (kind, frame) = match self.kind {
            ClientKind::Window => ("window", "top-level"),
            ClientKind::Frame => ("window", "nested"),
            ClientKind::Worker => ("worker", "none"),
            ClientKind::SharedWorker => ("sharedworker", "none"),
        };
        json!({"id": self.id, "url": self.url, "kind": kind, "frameType": frame,
            "visible": visible, "focused": visible})
    }

    pub(super) fn send(&mut self, message: &Value) {
        let payload = message.to_string();
        match (&self.sink, self.channel) {
            (Some(sink), Some(channel)) => {
                let _ = sink.try_send(channel, payload);
            }
            _ if self.waiting_messages.len() < MAX_WAITING_MESSAGES => {
                self.waiting_messages.push(payload);
            }
            _ => {}
        }
    }
}

pub(super) struct Registration {
    pub(super) id: u32,
    pub(super) origin: String,
    pub(super) scope: String,
    pub(super) update_via_cache: String,
    pub(super) installing: Option<u32>,
    pub(super) waiting: Option<u32>,
    pub(super) active: Option<u32>,
    /// It is gone for script, but its pages keep it until they close.
    pub(super) unregistered: bool,
    pub(super) checked: Instant,
}

impl Registration {
    pub(super) fn newest(&self) -> Option<u32> {
        self.installing.or(self.waiting).or(self.active)
    }

    pub(super) fn workers(&self) -> impl Iterator<Item = u32> {
        [self.installing, self.waiting, self.active]
            .into_iter()
            .flatten()
    }
}

pub(super) enum WorkerKind {
    Service {
        registration: u32,
    },
    Shared {
        name: String,
        credentials: String,
        secure: bool,
        /// Pages with a port to it.
        connections: Vec<Connection>,
    },
}

pub(super) struct Connection {
    pub(super) key: ClientKey,
    pub(super) channel: u32,
    pub(super) sink: WorkerServiceSink,
}

pub(super) struct Worker {
    pub(super) id: u32,
    pub(super) origin: String,
    pub(super) url: String,
    pub(super) module: bool,
    pub(super) kind: WorkerKind,
    /// The service worker's lifecycle state, as script sees it.
    pub(super) state: &'static str,
    pub(super) skip_waiting: bool,
    pub(super) handles_fetch: bool,
    pub(super) scripts: BTreeMap<String, Arc<StoredScript>>,
    pub(super) run: Option<Run>,
    /// Requests that wait for the worker to become active.
    pub(super) held: Vec<String>,
}

/// One start of a worker. A stopped service worker starts again with a new number.
pub(super) struct Run {
    pub(super) id: u32,
    pub(super) host: Arc<Host>,
    pub(super) started: bool,
    /// Messages for a worker that is still running its script.
    pub(super) queue: Vec<String>,
    pub(super) began: Instant,
    pub(super) used: Instant,
    pub(super) on_start: Vec<mpsc::Sender<Result<(), String>>>,
}

pub(super) struct Event {
    pub(super) worker: u32,
    pub(super) began: Instant,
    pub(super) kind: EventKind,
}

pub(super) enum EventKind {
    Install(mpsc::Sender<bool>),
    Activate,
    Message,
    Fetch {
        replies: mpsc::Sender<FetchReply>,
        /// What is left: the response, and the event's own promises. Either can end first.
        remaining: u8,
    },
}

#[derive(Default)]
pub(super) struct State {
    next_id: u32,
    pub(super) clients: HashMap<ClientKey, Client>,
    /// Identifiers of clients whose documents have not arrived yet.
    pub(super) reserved: HashMap<ClientKey, String>,
    pub(super) navigations: HashMap<TabId, String>,
    pub(super) registrations: BTreeMap<u32, Registration>,
    pub(super) workers: HashMap<u32, Worker>,
    pub(super) hosts: HashMap<String, Arc<Host>>,
    pub(super) events: HashMap<u32, Event>,
    pub(super) opaque_responses: HashMap<String, (Instant, StreamingFetchResponse)>,
    pub(super) updates: Vec<(Instant, u32)>,
    pub(super) hidden_tabs: HashSet<TabId>,
    /// The registrations on disk are out of date.
    pub(super) unsaved: bool,
}

impl State {
    /// Numbers for registrations, workers, their runs and events. They stay below the bit that
    /// marks a worker thread.
    pub(super) fn allocate(&mut self) -> u32 {
        self.next_id = (self.next_id + 1) & 0x7fff_ffff;
        self.next_id.max(1)
    }

    pub(super) fn describe_worker(&self, id: Option<u32>) -> Value {
        id.and_then(|id| self.workers.get(&id)).map_or(
            Value::Null,
            |worker| json!({"id": worker.id, "url": worker.url, "state": worker.state}),
        )
    }

    pub(super) fn describe(&self, registration: &Registration) -> Value {
        json!({
            "id": registration.id,
            "scope": registration.scope,
            "updateViaCache": registration.update_via_cache,
            "installing": self.describe_worker(registration.installing),
            "waiting": self.describe_worker(registration.waiting),
            "active": self.describe_worker(registration.active),
        })
    }

    /// The registration that covers a URL.
    pub(super) fn match_registration(&self, origin: &str, url: &str) -> Option<u32> {
        let candidates = || {
            self.registrations
                .values()
                .filter(|registration| registration.origin == origin && !registration.unregistered)
        };
        let scope = better_web_browser::service_worker::longest_match(
            candidates().map(|registration| registration.scope.as_str()),
            url,
        )?;
        candidates()
            .find(|registration| registration.scope == scope)
            .map(|registration| registration.id)
    }

    pub(super) fn active_worker(&self, registration: Option<u32>) -> Option<u32> {
        self.registrations.get(&registration?)?.active
    }

    pub(super) fn has_clients(&self, registration: u32) -> bool {
        self.clients
            .values()
            .any(|client| client.controller == Some(registration))
    }

    /// Tells the pages of its origin, and its own workers, what a registration looks like now.
    pub(super) fn broadcast(&mut self, registration: u32, update_found: bool) {
        let Some(record) = self.registrations.get(&registration) else {
            return;
        };
        let message = json!({"type": "registration", "registration": self.describe(record),
            "updateFound": update_found});
        let workers: Vec<_> = record.workers().collect();
        let origin = record.origin.clone();
        for client in self.clients.values_mut() {
            if client.channel.is_some() && client.origin.as_deref() == Some(&origin) {
                client.send(&message);
            }
        }
        for worker in workers {
            if self
                .workers
                .get(&worker)
                .is_some_and(|worker| worker.run.is_some())
            {
                self.post(worker, message.to_string());
            }
        }
        self.answer_ready(registration);
    }

    /// Settles `navigator.serviceWorker.ready` for pages a registration covers.
    pub(super) fn answer_ready(&mut self, registration: u32) {
        let Some(record) = self
            .registrations
            .get(&registration)
            .filter(|record| record.active.is_some() && !record.unregistered)
        else {
            return;
        };
        let described = self.describe(record);
        let keys: Vec<_> = self
            .clients
            .values()
            .filter(|client| !client.ready_requests.is_empty())
            .filter(|client| {
                client.origin.as_deref().is_some_and(|origin| {
                    self.match_registration(origin, &client.url) == Some(registration)
                })
            })
            .map(|client| client.key)
            .collect();
        for key in keys {
            let client = self.clients.get_mut(&key).expect("client was just found");
            for request in std::mem::take(&mut client.ready_requests) {
                client
                    .send(&json!({"type": "reply", "request": request, "registration": described}));
            }
        }
    }

    /// Makes a registration's active worker the controller of these clients.
    pub(super) fn control(&mut self, clients: &[ClientKey], registration: u32) {
        let worker = self.describe_worker(self.active_worker(Some(registration)));
        for key in clients {
            if let Some(client) = self.clients.get_mut(key) {
                client.controller = Some(registration);
                if client.channel.is_some() {
                    client.send(&json!({"type": "controller", "worker": worker, "notify": true}));
                }
            }
        }
    }

    /// Queues a message for a worker that runs already. False means that it does not.
    pub(super) fn post(&mut self, worker: u32, payload: String) -> bool {
        let Some(run) = self
            .workers
            .get_mut(&worker)
            .and_then(|worker| worker.run.as_mut())
        else {
            return false;
        };
        run.used = Instant::now();
        if run.started {
            run.host.send(run.id, payload)
        } else {
            run.queue.push(payload);
            true
        }
    }

    /// Ends a worker's current run. Whatever waited for it hears that it failed.
    pub(super) fn end_run(&mut self, worker: u32, reason: &str) {
        let Some(run) = self
            .workers
            .get_mut(&worker)
            .and_then(|worker| worker.run.take())
        else {
            return;
        };
        run.host
            .send(run.id, json!({"type": "terminate"}).to_string());
        for waiter in run.on_start {
            let _ = waiter.send(Err(reason.into()));
        }
        let ended: Vec<_> = self
            .events
            .iter()
            .filter(|(_, event)| event.worker == worker)
            .map(|(id, _)| *id)
            .collect();
        for id in ended {
            if let Some(EventKind::Fetch { replies, remaining }) =
                self.events.get_mut(&id).map(|event| &mut event.kind)
            {
                // A worker that cannot start leaves its pages to the network.
                let _ = replies.send(if run.started {
                    FetchReply::Failed(reason.into())
                } else {
                    FetchReply::Fallback
                });
                *remaining = 1;
            }
            self.finish_event(id, false);
        }
        let key = (
            run.host.tab,
            WorkerServices::host_document(),
            run_client(run.id),
        );
        self.clients.remove(&key);
    }

    /// Discards a service worker for good.
    pub(super) fn discard(&mut self, worker: u32) {
        self.end_run(worker, "the service worker was replaced");
        if let Some(worker) = self.workers.remove(&worker) {
            for payload in worker.held {
                self.release_held(&payload);
            }
        }
    }

    /// Leaves a request that no worker will see to the network.
    pub(super) fn release_held(&mut self, payload: &str) {
        let event = serde_json::from_str::<Value>(payload)
            .ok()
            .and_then(|payload| payload["event"].as_u64());
        if let Some(event) = event.and_then(|event| self.events.remove(&(event as u32)))
            && let EventKind::Fetch { replies, .. } = event.kind
        {
            let _ = replies.send(FetchReply::Fallback);
        }
    }

    /// Records that an event is over, or for a request that one of its two parts is.
    pub(super) fn finish_event(&mut self, id: u32, ok: bool) {
        if let Some(EventKind::Fetch { remaining, .. }) =
            self.events.get_mut(&id).map(|event| &mut event.kind)
            && *remaining > 1
        {
            *remaining -= 1;
            return;
        }
        let Some(event) = self.events.remove(&id) else {
            return;
        };
        match event.kind {
            EventKind::Install(result) => {
                let _ = result.send(ok);
            }
            // A failed activation still activates the worker.
            EventKind::Activate => self.activated(event.worker),
            EventKind::Message | EventKind::Fetch { .. } => {}
        }
    }
}

/// The Fetch client of a worker run, as the hidden process names it.
pub(super) fn run_client(run: u32) -> u64 {
    (1_u64 << 63) | u64::from(run)
}

pub(super) fn tuple_origin(client: &RendererFetchClient) -> Option<String> {
    let origin = client.origin.serialize();
    (origin != "null").then_some(origin)
}
