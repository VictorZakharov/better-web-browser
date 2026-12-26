//! How a service worker moves through its states, and which clients it controls.
//! https://w3c.github.io/ServiceWorker/#service-worker-lifetime

use super::WorkerServices;
use super::host::Host;
use super::state::{
    Client, ClientKind, Event, EventKind, Registration, Run, State, Worker, WorkerKind, run_client,
};
use better_web_browser::service_worker::{StoredRegistration, StoredScript, StoredWorker};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Instant;

impl State {
    pub(super) fn restore(&mut self, stored: StoredRegistration) {
        let Ok(scope) = better_web_browser::fetch::FetchUrl::parse(&stored.scope) else {
            return;
        };
        let (id, origin) = (self.allocate(), scope.origin().serialize());
        let mut restore = |worker: Option<StoredWorker>, state| {
            worker.map(|worker| {
                let kind = WorkerKind::Service { registration: id };
                let id = self.add_worker(&origin, worker.url, worker.module, kind);
                let record = self.workers.get_mut(&id).expect("worker was just added");
                record.state = state;
                record.handles_fetch = worker.handles_fetch;
                record.scripts = worker
                    .scripts
                    .into_iter()
                    .map(|(url, script)| (url, Arc::new(script)))
                    .collect();
                id
            })
        };
        let waiting = restore(stored.waiting, "installed");
        // An interrupted activation counts as done: its event is not sent twice.
        let active = restore(stored.active, "activated");
        self.registrations.insert(
            id,
            Registration {
                id,
                origin,
                scope: stored.scope,
                update_via_cache: stored.update_via_cache,
                installing: None,
                waiting,
                active,
                unregistered: false,
                checked: Instant::now(),
            },
        );
    }

    /// What the next start of the browser needs. An unfinished installation starts over.
    pub(super) fn stored(&self) -> Vec<StoredRegistration> {
        let store = |id: Option<u32>| {
            id.and_then(|id| self.workers.get(&id))
                .map(|worker| StoredWorker {
                    url: worker.url.clone(),
                    module: worker.module,
                    handles_fetch: worker.handles_fetch,
                    scripts: worker
                        .scripts
                        .iter()
                        .map(|(url, script)| (url.clone(), StoredScript::clone(script)))
                        .collect(),
                })
        };
        self.registrations
            .values()
            .filter(|record| !record.unregistered)
            .filter(|record| record.waiting.or(record.active).is_some())
            .map(|record| StoredRegistration {
                scope: record.scope.clone(),
                update_via_cache: record.update_via_cache.clone(),
                waiting: store(record.waiting),
                active: store(record.active),
            })
            .collect()
    }

    pub(super) fn add_worker(
        &mut self,
        origin: &str,
        url: String,
        module: bool,
        kind: WorkerKind,
    ) -> u32 {
        let id = self.allocate();
        self.workers.insert(
            id,
            Worker {
                id,
                origin: origin.into(),
                url,
                module,
                kind,
                state: "parsed",
                skip_waiting: false,
                handles_fetch: false,
                scripts: BTreeMap::new(),
                run: None,
                held: Vec::new(),
            },
        );
        id
    }

    /// Starts a worker unless it runs already.
    pub(super) fn start(&mut self, services: &WorkerServices, id: u32) -> Result<(), String> {
        let worker = self.workers.get(&id).ok_or("the worker is gone")?;
        if worker.run.is_some() {
            return Ok(());
        }
        let origin = worker.origin.clone();
        let host = match self.hosts.get(&origin) {
            Some(host) => Arc::clone(host),
            None => {
                let host = Host::spawn(services.clone(), origin.clone())?;
                self.hosts.insert(origin.clone(), Arc::clone(&host));
                host
            }
        };
        let run = self.allocate();
        let worker = &self.workers[&id];
        let (name, credentials, secure, info) = match &worker.kind {
            WorkerKind::Service { registration } => {
                let record = self
                    .registrations
                    .get(registration)
                    .ok_or("the registration is gone")?;
                let info = json!({"kind": "service", "registration": self.describe(record),
                    "worker": self.describe_worker(Some(id))});
                (String::new(), "same-origin".to_owned(), true, info)
            }
            WorkerKind::Shared {
                name,
                credentials,
                secure,
                ..
            } => (
                name.clone(),
                credentials.clone(),
                *secure,
                json!({"kind": "shared"}),
            ),
        };
        let url = worker.url.clone();
        let start = json!({"type": "start", "url": url, "name": name, "module": worker.module,
            "credentials": credentials, "secure": secure, "info": info});
        if matches!(worker.kind, WorkerKind::Shared { .. }) {
            // A shared worker is a client itself: a service worker can answer its requests.
            let key = (host.tab, WorkerServices::host_document(), run_client(run));
            self.add_client(key, url, Some(origin), ClientKind::SharedWorker, None);
        }
        if !host.send(run, start.to_string()) {
            return Err("the worker process is not available".into());
        }
        let now = Instant::now();
        self.workers.get_mut(&id).expect("worker is known").run = Some(Run {
            id: run,
            host,
            started: false,
            queue: Vec::new(),
            began: now,
            used: now,
            on_start: Vec::new(),
        });
        services.keep_up(self);
        Ok(())
    }

    /// Sends an event to a service worker, starting it if necessary. Requests and messages wait
    /// until the worker is active.
    pub(super) fn dispatch(
        &mut self,
        services: &WorkerServices,
        worker: u32,
        kind: EventKind,
        mut payload: Value,
    ) -> Result<u32, String> {
        self.start(services, worker)?;
        let id = self.allocate();
        payload["event"] = id.into();
        let held =
            matches!(kind, EventKind::Fetch { .. }) && self.workers[&worker].state == "activating";
        self.events.insert(
            id,
            Event {
                worker,
                began: Instant::now(),
                kind,
            },
        );
        if held {
            let worker = self.workers.get_mut(&worker).expect("worker is known");
            worker.held.push(payload.to_string());
        } else if !self.post(worker, payload.to_string()) {
            self.events.remove(&id);
            return Err("the worker process has too many messages waiting".into());
        }
        Ok(id)
    }

    /// Adds a client. A matching registration controls it from the start.
    pub(super) fn add_client(
        &mut self,
        key: super::state::ClientKey,
        url: String,
        origin: Option<String>,
        kind: ClientKind,
        sink: Option<better_web_browser::renderer_process::WorkerServiceSink>,
    ) {
        let controller = origin
            .as_deref()
            .filter(|origin| {
                better_web_browser::fetch::Origin::parse(origin)
                    .is_ok_and(|origin| origin.is_potentially_trustworthy())
            })
            .and_then(|origin| self.match_registration(origin, &url))
            .filter(|registration| self.active_worker(Some(*registration)).is_some());
        let id = self.reserve(key);
        self.reserved.remove(&key);
        self.clients.insert(
            key,
            Client {
                id,
                key,
                url,
                origin,
                kind,
                controller,
                sink,
                channel: None,
                waiting_messages: Vec::new(),
                ready_requests: Vec::new(),
            },
        );
    }

    /// The identifier that a client has, or will have once its document arrives.
    pub(super) fn reserve(&mut self, key: super::state::ClientKey) -> String {
        if let Some(client) = self.clients.get(&key) {
            return client.id.clone();
        }
        self.reserved.entry(key).or_insert_with(random_id).clone()
    }

    /// Activates a waiting worker when nothing uses the old one any more.
    /// https://w3c.github.io/ServiceWorker/#try-activate-algorithm
    pub(super) fn try_activate(&mut self, services: &WorkerServices, id: u32) {
        let Some(record) = self.registrations.get(&id) else {
            return;
        };
        let Some(waiting) = record.waiting else {
            return;
        };
        if record.active.is_some() && self.has_clients(id) && !self.workers[&waiting].skip_waiting {
            return;
        }
        let record = self.registrations.get_mut(&id).expect("record is known");
        let old = record.active.replace(waiting);
        record.waiting = None;
        self.workers
            .get_mut(&waiting)
            .expect("worker is known")
            .state = "activating";
        self.broadcast(id, false);
        if let Some(old) = old {
            self.discard(old);
        }
        let controlled: Vec<_> = self
            .clients
            .values()
            .filter(|client| client.controller == Some(id))
            .map(|client| client.key)
            .collect();
        self.control(&controlled, id);
        self.unsaved = true;
        let event = json!({"type": "activate"});
        if self
            .dispatch(services, waiting, EventKind::Activate, event)
            .is_err()
        {
            self.activated(waiting);
        }
    }

    /// The activate event is over, whatever came of it.
    pub(super) fn activated(&mut self, id: u32) {
        let Some(worker) = self
            .workers
            .get_mut(&id)
            .filter(|worker| worker.state == "activating")
        else {
            return;
        };
        worker.state = "activated";
        let held = std::mem::take(&mut worker.held);
        let WorkerKind::Service { registration } = worker.kind else {
            return;
        };
        self.broadcast(registration, false);
        let running = worker_runs(&self.workers, id);
        for payload in held {
            if !running || !self.post(id, payload.clone()) {
                self.release_held(&payload);
            }
        }
    }

    /// Removes an unregistered registration once its last page has gone.
    pub(super) fn try_clear(&mut self, id: u32) {
        let gone = |record: &&Registration| record.unregistered;
        if self.registrations.get(&id).filter(gone).is_none() || self.has_clients(id) {
            return;
        }
        let record = self.registrations.get_mut(&id).expect("record is known");
        let workers: Vec<_> = record.workers().collect();
        (record.installing, record.waiting, record.active) = (None, None, None);
        self.broadcast(id, false);
        for worker in workers {
            self.discard(worker);
        }
        self.registrations.remove(&id);
    }

    /// Removes clients, which can free their registration's waiting worker.
    pub(super) fn retire_clients(
        &mut self,
        services: &WorkerServices,
        retired: impl Fn(&Client) -> bool,
    ) {
        let (gone, kept): (HashMap<_, _>, HashMap<_, _>) = std::mem::take(&mut self.clients)
            .into_iter()
            .partition(|(_, client)| retired(client));
        self.clients = kept;
        for client in gone.values() {
            self.forget_client(client);
        }
        let mut registrations: Vec<_> = gone
            .values()
            .filter_map(|client| client.controller)
            .collect();
        registrations.sort_unstable();
        registrations.dedup();
        for registration in registrations {
            self.try_activate(services, registration);
            self.try_clear(registration);
        }
    }

    /// Closes the ports that a client left in workers. A shared worker without pages ends.
    fn forget_client(&mut self, client: &Client) {
        let mut unused = Vec::new();
        let mut closed = Vec::new();
        for worker in self.workers.values_mut() {
            match &mut worker.kind {
                WorkerKind::Shared { connections, .. } => {
                    let before = connections.len();
                    connections.retain(|connection| {
                        let gone = connection.key == client.key;
                        if gone {
                            closed.push((worker.id, connection.channel.to_string()));
                        }
                        !gone
                    });
                    if before > 0 && connections.is_empty() {
                        unused.push(worker.id);
                    }
                }
                WorkerKind::Service { .. } => {
                    if worker.run.is_some() && client.channel.is_some() {
                        closed.push((worker.id, client.id.clone()));
                    }
                }
            }
        }
        for (worker, client) in closed {
            self.post(
                worker,
                json!({"type": "clientGone", "client": client}).to_string(),
            );
        }
        for worker in unused {
            self.end_run(worker, "the shared worker has no pages");
            self.workers.remove(&worker);
        }
    }
}

fn worker_runs(workers: &HashMap<u32, Worker>, id: u32) -> bool {
    workers.get(&id).is_some_and(|worker| worker.run.is_some())
}

/// A random UUID. Clients are known by one, and nobody can guess that of a kept response.
pub(super) fn random_id() -> String {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    [
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..],
    ]
    .join("-")
}
