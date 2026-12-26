//! What workers ask for: messages to pages, answers to events, and the `clients` interface.

use super::WorkerServices;
use super::fetch::FetchReply;
use super::host::Host;
use super::jobs::{Job, Resolver};
use super::messages::FromWorker;
use super::state::{ClientKind, EventKind, State, WorkerKind};
use base64::Engine as _;
use serde_json::{Value, json};
use std::sync::Arc;

impl WorkerServices {
    /// Handles a message from one run of a worker. A late one, from a run that was stopped, has
    /// no worker and is dropped.
    pub(super) fn worker_message(&self, host: &Host, run: u32, message: FromWorker) {
        self.with(|state| {
            let id = state.workers.values().find_map(|worker| {
                let current = worker.run.as_ref()?;
                (current.id == run && current.host.tab == host.tab).then_some(worker.id)
            });
            if let Some(id) = id {
                self.handle(state, id, message);
            }
        });
    }

    /// The hidden process ended, and every worker in it.
    pub(super) fn host_ended(&self, origin: &str, host: &Arc<Host>, error: Option<String>) {
        self.with(|state| {
            if state
                .hosts
                .get(origin)
                .is_some_and(|current| Arc::ptr_eq(current, host))
            {
                state.hosts.remove(origin);
            }
            let reason = error.unwrap_or_else(|| "the worker process was stopped".into());
            let lost: Vec<_> = state
                .workers
                .values()
                .filter(|worker| {
                    worker
                        .run
                        .as_ref()
                        .is_some_and(|run| Arc::ptr_eq(&run.host, host))
                })
                .map(|worker| worker.id)
                .collect();
            for worker in lost {
                state.worker_ended(worker, Some(&reason));
            }
        });
    }

    fn handle(&self, state: &mut State, id: u32, message: FromWorker) {
        match message {
            FromWorker::Wake => {}
            FromWorker::Started => {
                let Some(run) = state
                    .workers
                    .get_mut(&id)
                    .and_then(|worker| worker.run.as_mut())
                else {
                    return;
                };
                run.started = true;
                let (queue, waiters) = (
                    std::mem::take(&mut run.queue),
                    std::mem::take(&mut run.on_start),
                );
                for waiter in waiters {
                    let _ = waiter.send(Ok(()));
                }
                for payload in queue {
                    state.post(id, payload);
                }
            }
            FromWorker::Ended { error } => state.worker_ended(id, error.as_deref()),
            FromWorker::HandlesFetch => {
                if let Some(worker) = state.workers.get_mut(&id) {
                    worker.handles_fetch = true;
                }
            }
            FromWorker::Port {
                client,
                endpoint,
                data,
            } => state.port_to_page(id, &client, endpoint, data),
            FromWorker::ClientMessage { client, data } => {
                let worker = state.describe_worker(Some(id));
                let origin = state.workers[&id].origin.clone();
                if let Some(client) = state
                    .clients
                    .values_mut()
                    .find(|record| record.id == client && record.origin.as_deref() == Some(&origin))
                {
                    client.send(&json!({"type": "message", "worker": worker, "data": data}));
                }
            }
            FromWorker::Done { event, ok } => {
                if state
                    .events
                    .get(&event)
                    .is_some_and(|event| event.worker == id)
                {
                    state.finish_event(event, ok);
                }
            }
            FromWorker::Respond { event, head } => {
                // An opaque response's content comes from the browser, so nothing follows.
                let last = head.response_type.starts_with("opaque");
                state.fetch_reply(id, event, FetchReply::Head(head), last);
            }
            FromWorker::Chunk { event, data } => {
                let reply = base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_or_else(
                        |error| FetchReply::Failed(error.to_string()),
                        FetchReply::Chunk,
                    );
                state.fetch_reply(id, event, reply, false);
            }
            FromWorker::End { event } => state.fetch_reply(id, event, FetchReply::End, true),
            FromWorker::Fallback { event } => {
                state.fetch_reply(id, event, FetchReply::Fallback, true);
            }
            FromWorker::FetchError { event, message } => {
                state.fetch_reply(id, event, FetchReply::Failed(message), true);
            }
            message => self.service_call(state, id, message),
        }
    }

    fn service_call(&self, state: &mut State, id: u32, message: FromWorker) {
        let WorkerKind::Service { registration } = state.workers[&id].kind else {
            return;
        };
        let origin = state.workers[&id].origin.clone();
        match message {
            FromWorker::SkipWaiting { request } => {
                if let Some(worker) = state.workers.get_mut(&id) {
                    worker.skip_waiting = true;
                }
                state.reply_to_worker(id, request, Ok(Value::Null));
                state.try_activate(self, registration);
            }
            FromWorker::Claim { request } => {
                let result = self.claim(state, id, registration, &origin);
                state.reply_to_worker(id, request, result);
            }
            FromWorker::GetClient { request, client } => {
                let found = state
                    .clients
                    .values()
                    .find(|record| record.id == client && record.origin.as_deref() == Some(&origin))
                    .map(|client| client.describe(!state.hidden_tabs.contains(&client.key.0)));
                state.reply_to_worker(id, request, Ok(found.unwrap_or_default()));
            }
            FromWorker::MatchAll {
                request,
                kind,
                uncontrolled,
            } => {
                let mut found: Vec<_> = state
                    .clients
                    .values()
                    .filter(|client| client.origin.as_deref() == Some(&origin))
                    .filter(|client| {
                        uncontrolled
                            || client.controller == Some(registration)
                                && state.active_worker(client.controller) == Some(id)
                    })
                    .filter(|client| match client.kind {
                        ClientKind::Window | ClientKind::Frame => {
                            matches!(kind.as_str(), "window" | "all")
                        }
                        ClientKind::Worker => matches!(kind.as_str(), "worker" | "all"),
                        ClientKind::SharedWorker => {
                            matches!(kind.as_str(), "sharedworker" | "all")
                        }
                    })
                    .collect();
                found.sort_by_key(|client| (client.key.0.get(), client.key.1.get(), client.key.2));
                let described = found
                    .into_iter()
                    .map(|client| client.describe(!state.hidden_tabs.contains(&client.key.0)))
                    .collect();
                state.reply_to_worker(id, request, Ok(Value::Array(described)));
            }
            FromWorker::Update {
                request,
                registration,
            } => self.queue(
                origin,
                Job::Update { registration },
                Some(Resolver::worker(id, request)),
            ),
            FromWorker::Unregister {
                request,
                registration,
            } => self.queue(
                origin,
                Job::Unregister { registration },
                Some(Resolver::worker(id, request)),
            ),
            _ => {}
        }
    }

    /// https://w3c.github.io/ServiceWorker/#clients-claim
    fn claim(
        &self,
        state: &mut State,
        id: u32,
        registration: u32,
        origin: &str,
    ) -> Result<Value, (&'static str, String)> {
        if state.active_worker(Some(registration)) != Some(id) {
            return Err((
                "InvalidStateError",
                "Only the active worker can claim clients".into(),
            ));
        }
        let claimed: Vec<_> = state
            .clients
            .values()
            .filter(|client| {
                client.origin.as_deref() == Some(origin)
                    && client.controller != Some(registration)
                    && state.match_registration(origin, &client.url) == Some(registration)
            })
            .map(|client| (client.key, client.controller))
            .collect();
        let keys: Vec<_> = claimed.iter().map(|(key, _)| *key).collect();
        state.control(&keys, registration);
        for previous in claimed.into_iter().filter_map(|(_, previous)| previous) {
            state.try_activate(self, previous);
            state.try_clear(previous);
        }
        Ok(Value::Null)
    }
}

impl State {
    pub(super) fn reply_to_worker(
        &mut self,
        worker: u32,
        request: u32,
        result: Result<Value, (&'static str, String)>,
    ) {
        let reply = match result {
            Ok(value) => json!({"type": "reply", "request": request, "value": value}),
            Err((name, message)) => json!({"type": "reply", "request": request,
                "error": {"name": name, "message": message}}),
        };
        self.post(worker, reply.to_string());
    }

    /// Passes part of a response on. Only the worker that has the request can answer it.
    fn fetch_reply(&mut self, worker: u32, event: u32, reply: FetchReply, last: bool) {
        let Some(EventKind::Fetch { replies, .. }) = self
            .events
            .get(&event)
            .filter(|event| event.worker == worker)
            .map(|event| &event.kind)
        else {
            return;
        };
        let _ = replies.send(reply);
        if last {
            self.finish_event(event, true);
        }
    }

    fn port_to_page(&mut self, worker: u32, client: &str, endpoint: u32, data: Option<String>) {
        let Some(record) = self.workers.get(&worker) else {
            return;
        };
        let message = |worker: u32| json!({"type": "port", "worker": worker, "endpoint": endpoint, "data": data});
        match &record.kind {
            WorkerKind::Shared { connections, .. } => {
                if let Some(connection) = connections
                    .iter()
                    .find(|connection| connection.channel.to_string() == client)
                {
                    let _ = connection
                        .sink
                        .try_send(connection.channel, message(0).to_string());
                }
            }
            WorkerKind::Service { .. } => {
                let origin = record.origin.clone();
                if let Some(client) = self.clients.values_mut().find(|candidate| {
                    candidate.id == client && candidate.origin.as_deref() == Some(&origin)
                }) {
                    client.send(&message(worker));
                }
            }
        }
    }

    /// A worker's thread is over: it closed itself, could not start, or lost its process.
    fn worker_ended(&mut self, id: u32, error: Option<&str>) {
        let reason = error.unwrap_or("the worker closed itself");
        self.end_run(id, reason);
        let shared = self
            .workers
            .get(&id)
            .is_some_and(|worker| matches!(worker.kind, WorkerKind::Shared { .. }));
        if shared
            && let Some(worker) = self.workers.remove(&id)
            && let WorkerKind::Shared { connections, .. } = worker.kind
        {
            let kind = if error.is_some() { "error" } else { "closed" };
            let message = json!({"type": kind, "message": reason}).to_string();
            for connection in connections {
                let _ = connection
                    .sink
                    .try_send(connection.channel, message.clone());
            }
        }
    }
}
