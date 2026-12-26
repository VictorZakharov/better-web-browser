//! The clients that a worker can reach.

use super::*;

/// A worker began to run, so what was sent to it meanwhile can go on.
pub(super) fn worker_started(state: &mut State, id: u32) {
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

pub(super) fn client_message(state: &mut State, id: u32, client: &str, data: &str) {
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

impl State {
    /// https://w3c.github.io/ServiceWorker/#clients-matchall
    pub(super) fn matching_clients(
        &self,
        id: u32,
        registration: u32,
        kind: &str,
        uncontrolled: bool,
    ) -> Value {
        let origin = self.workers[&id].origin.as_str();
        let mut found: Vec<_> = self
            .clients
            .values()
            .filter(|client| client.origin.as_deref() == Some(origin))
            .filter(|client| {
                uncontrolled
                    || client.controller == Some(registration)
                        && self.active_worker(client.controller) == Some(id)
            })
            .filter(|client| is_kind(&client.kind, kind))
            .collect();
        found.sort_by_key(|client| (client.key.0.get(), client.key.1.get(), client.key.2));
        found
            .into_iter()
            .map(|client| client.describe(!self.hidden_tabs.contains(&client.key.0)))
            .collect()
    }
}

fn is_kind(client: &ClientKind, wanted: &str) -> bool {
    match client {
        ClientKind::Window | ClientKind::Frame => matches!(wanted, "window" | "all"),
        ClientKind::Worker => matches!(wanted, "worker" | "all"),
        ClientKind::SharedWorker => matches!(wanted, "sharedworker" | "all"),
    }
}
