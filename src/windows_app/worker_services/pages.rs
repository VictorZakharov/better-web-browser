//! What pages ask for: shared workers, registrations, and messages to workers.

use super::super::renderer_fetch::RendererFetchClient;
use super::super::tabs::TabId;
use super::WorkerServices;
use super::jobs::{Job, Resolver};
use super::messages::FromPage;
use super::state::{ClientKey, ClientKind, Connection, EventKind, State, WorkerKind, tuple_origin};
use better_web_browser::fetch::RequestDestination;
use better_web_browser::renderer_process::WorkerServiceSink;
use better_web_browser::renderer_protocol::DocumentId;
use better_web_browser::service_worker::{RegistrationError, registration_scope};
use serde_json::{Value, json};

/// The page behind a message, as the browser knows it.
pub(super) struct Sender {
    key: ClientKey,
    client: RendererFetchClient,
    channel: u32,
    sink: WorkerServiceSink,
}

impl WorkerServices {
    /// A top-level document is about to start. Returns its controller for `DocumentStart`.
    pub(in crate::windows_app) fn document_created(
        &self,
        tab: TabId,
        document: DocumentId,
        url: &str,
        sink: WorkerServiceSink,
    ) -> String {
        let origin = better_web_browser::fetch::Origin::parse(url)
            .ok()
            .map(|origin| origin.serialize())
            .filter(|origin| origin != "null");
        let url = url.split('#').next().unwrap_or(url).to_owned();
        self.with(|state| {
            let key = (tab, document, 0);
            if let Some(id) = state.navigations.remove(&tab) {
                state.reserved.insert(key, id);
            }
            state.add_client(key, url, origin, ClientKind::Window, Some(sink));
            // Only now: a page that follows another in the same scope keeps its old worker.
            state.retire_clients(self, |client| {
                client.key.0 == tab && client.key.1 != document
            });
            state
                .reserved
                .retain(|key, _| key.0 != tab || key.1 == document);
            let controller = state.clients[&key].controller;
            match state.describe_worker(state.active_worker(controller)) {
                Value::Null => String::new(),
                worker => worker.to_string(),
            }
        })
    }

    pub(in crate::windows_app) fn retire_tab(&self, tab: TabId) {
        self.with(|state| {
            state.navigations.remove(&tab);
            state.hidden_tabs.remove(&tab);
            state.reserved.retain(|key, _| key.0 != tab);
            state.retire_clients(self, |client| client.key.0 == tab);
        });
    }

    pub(in crate::windows_app) fn set_tab_visible(&self, tab: TabId, visible: bool) {
        self.with(|state| {
            if visible {
                state.hidden_tabs.remove(&tab);
            } else {
                state.hidden_tabs.insert(tab);
            }
        });
    }

    pub(in crate::windows_app) fn page_message(
        &self,
        key: ClientKey,
        client: RendererFetchClient,
        channel: u32,
        sink: WorkerServiceSink,
        payload: &str,
    ) {
        let Ok(message) = serde_json::from_str::<FromPage>(payload) else {
            return;
        };
        let sender = Sender {
            key,
            client,
            channel,
            sink,
        };
        match message {
            FromPage::SharedConnect {
                url,
                name,
                module,
                credentials,
            } => {
                let connected =
                    self.with(|state| self.connect(state, &sender, url, name, module, credentials));
                if let Err(message) = connected {
                    let error = json!({"type": "error", "message": message});
                    let _ = sender.sink.try_send(channel, error.to_string());
                }
            }
            FromPage::Port {
                worker: 0,
                endpoint,
                data,
            } => self.with(|state| {
                let shared = state.workers.values().find(|worker| {
                    matches!(&worker.kind, WorkerKind::Shared { connections, .. }
                    if connections.iter().any(|connection| {
                        connection.key == key && connection.channel == channel
                    }))
                });
                if let Some(worker) = shared.map(|worker| worker.id) {
                    state.post(
                        worker,
                        port_message(&channel.to_string(), endpoint, data.as_deref()),
                    );
                }
            }),
            message => self.service_worker_request(sender, message),
        }
    }

    /// https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworker
    fn connect(
        &self,
        state: &mut State,
        sender: &Sender,
        url: String,
        name: String,
        module: bool,
        credentials: String,
    ) -> Result<(), String> {
        let origin = shared_worker_origin(sender, &url)?;
        let worker = state.shared_worker(sender, &origin, (url, name, module, credentials))?;
        if let Err(error) = state.start(self, worker) {
            state.workers.remove(&worker);
            return Err(error);
        }
        if let Some(WorkerKind::Shared { connections, .. }) = state
            .workers
            .get_mut(&worker)
            .map(|worker| &mut worker.kind)
        {
            connections.push(Connection {
                key: sender.key,
                channel: sender.channel,
                sink: sender.sink.clone(),
            });
        }
        let connect = json!({"type": "connect", "client": sender.channel.to_string(),
            "origin": origin});
        state.post(worker, connect.to_string());
        Ok(())
    }

    fn service_worker_request(&self, sender: Sender, message: FromPage) {
        let Some(origin) = tuple_origin(&sender.client)
            .filter(|_| sender.client.origin.is_potentially_trustworthy())
        else {
            return;
        };
        match message {
            FromPage::Attach => self.with(|state| attach(state, &sender)),
            FromPage::Port {
                worker,
                endpoint,
                data,
            } => self.with(|state| {
                if let Some(client) = state.service_worker_sender(&sender, &origin, worker) {
                    let message = port_message(&client.id, endpoint, data.as_deref());
                    state.post(worker, message);
                }
            }),
            FromPage::WorkerMessage { worker, data } => self.with(|state| {
                let visible = !state.hidden_tabs.contains(&sender.key.0);
                if let Some(client) = state.service_worker_sender(&sender, &origin, worker) {
                    let message = json!({"type": "message", "origin": origin, "data": data,
                        "client": client.describe(visible)});
                    let _ = state.dispatch(self, worker, EventKind::Message, message);
                }
            }),
            message => self.registration_request(sender, origin, message),
        }
    }

    /// What a page asks about its origin's registrations.
    fn registration_request(&self, sender: Sender, origin: String, message: FromPage) {
        let key = sender.key;
        let resolver = |request| Resolver::page(key, request);
        match message {
            FromPage::Register {
                request,
                url,
                scope,
                module,
                update_via_cache,
            } => {
                let resolver = resolver(request);
                match self.check_script(&sender.client, &url, scope.as_deref()) {
                    Ok(scope) => self.queue(
                        origin,
                        Job::Register {
                            client: sender.client.url,
                            url,
                            scope,
                            module,
                            update_via_cache,
                        },
                        Some(resolver),
                    ),
                    Err(error) => self.with(|state| resolver.settle(state, Err(error))),
                }
            }
            FromPage::GetRegistration { request, url } => self.with(|state| {
                let found = state.match_registration(&origin, &url);
                let registration = found.map(|id| state.describe(&state.registrations[&id]));
                state.reply(key, request, json!({"registration": registration}));
            }),
            FromPage::GetRegistrations { request } => self.with(|state| {
                let registrations: Vec<_> = state
                    .registrations
                    .values()
                    .filter(|record| record.origin == origin && !record.unregistered)
                    .map(|record| state.describe(record))
                    .collect();
                state.reply(key, request, json!({"registrations": registrations}));
            }),
            FromPage::Ready { request } => {
                self.with(|state| state.await_ready(key, &origin, request))
            }
            FromPage::Update {
                request,
                registration,
            } => self.queue(
                origin,
                Job::Update { registration },
                Some(resolver(request)),
            ),
            FromPage::Unregister {
                request,
                registration,
            } => self.queue(
                origin,
                Job::Unregister { registration },
                Some(resolver(request)),
            ),
            _ => {}
        }
    }

    fn check_script(
        &self,
        client: &RendererFetchClient,
        url: &str,
        scope: Option<&str>,
    ) -> Result<String, RegistrationError> {
        let scope = registration_scope(&client.url, url, scope)?;
        client
            .policy
            .check_request(RequestDestination::Worker, url, 0)
            .map_err(|error| ("SecurityError", error.to_string()))?;
        Ok(scope)
    }
}

impl State {
    /// The client behind a message to a service worker of its origin.
    fn service_worker_sender(
        &self,
        sender: &Sender,
        origin: &str,
        worker: u32,
    ) -> Option<&super::state::Client> {
        if !self.owns_worker(origin, worker) {
            return None;
        }
        self.clients.get(&sender.key)
    }

    fn await_ready(&mut self, key: ClientKey, origin: &str, request: u32) {
        let Some(client) = self.clients.get_mut(&key) else {
            return;
        };
        client.ready_requests.push(request);
        let url = client.url.clone();
        if let Some(registration) = self.match_registration(origin, &url) {
            self.answer_ready(registration);
        }
    }

    /// Finds the shared worker that a page asks for, or adds it.
    fn shared_worker(
        &mut self,
        sender: &Sender,
        origin: &str,
        (url, name, module, credentials): (String, String, bool, String),
    ) -> Result<u32, String> {
        let existing = self.workers.values().find(|worker| {
            worker.origin == origin
                && worker.url == url
                && matches!(&worker.kind, WorkerKind::Shared { name: known, .. } if *known == name)
        });
        let Some(worker) = existing else {
            return Ok(self.add_worker(
                origin,
                url,
                module,
                WorkerKind::Shared {
                    name,
                    credentials,
                    secure: sender.client.origin.is_potentially_trustworthy(),
                    connections: Vec::new(),
                },
            ));
        };
        let same = worker.module == module
            && matches!(&worker.kind, WorkerKind::Shared { credentials: known, .. }
                if *known == credentials);
        if !same {
            return Err("a shared worker with this name has other options".into());
        }
        Ok(worker.id)
    }

    fn owns_worker(&self, origin: &str, worker: u32) -> bool {
        self.workers.get(&worker).is_some_and(|worker| {
            worker.origin == origin && matches!(worker.kind, WorkerKind::Service { .. })
        })
    }

    pub(super) fn reply(&mut self, key: ClientKey, request: u32, mut reply: Value) {
        reply["type"] = "reply".into();
        reply["request"] = request.into();
        if let Some(client) = self.clients.get_mut(&key) {
            client.send(&reply);
        }
    }
}

fn shared_worker_origin(sender: &Sender, url: &str) -> Result<String, String> {
    let origin = tuple_origin(&sender.client).ok_or("an opaque origin has no shared workers")?;
    let script =
        better_web_browser::fetch::FetchUrl::parse(url).map_err(|error| error.to_string())?;
    if script.origin().serialize() != origin {
        return Err("the script must be same-origin".into());
    }
    sender
        .client
        .policy
        .check_request(RequestDestination::Worker, url, 0)
        .map_err(|error| error.to_string())?;
    Ok(origin)
}

fn attach(state: &mut State, sender: &Sender) {
    let Some(client) = state.clients.get(&sender.key) else {
        return;
    };
    // The controller can have changed since the document started.
    let worker = state.describe_worker(state.active_worker(client.controller));
    let client = state.clients.get_mut(&sender.key).expect("client is known");
    client.channel = Some(sender.channel);
    client.sink = Some(sender.sink.clone());
    client.send(&json!({"type": "controller", "worker": worker, "notify": false}));
    for payload in std::mem::take(&mut client.waiting_messages) {
        let _ = sender.sink.try_send(sender.channel, payload);
    }
}

fn port_message(client: &str, endpoint: u32, data: Option<&str>) -> String {
    json!({"type": "port", "client": client, "endpoint": endpoint, "data": data}).to_string()
}
