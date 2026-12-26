//! Registering, updating and unregistering, one job at a time within an origin. Each job has a
//! thread, because it waits for the network and for the worker's own events.
//! https://w3c.github.io/ServiceWorker/#algorithms

use super::WorkerServices;
use super::state::{ClientKey, EventKind, Registration, State, WorkerKind};
use better_web_browser::service_worker::{
    MAX_REGISTRATIONS_PER_ORIGIN, RegistrationError, StoredScript, scope_is_allowed,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Slightly longer than the upkeep limits, which normally end a stuck worker first.
const START_WAIT: Duration = Duration::from_secs(65);
const INSTALL_WAIT: Duration = Duration::from_secs(300);

pub(super) enum Job {
    Register {
        client: String,
        url: String,
        scope: String,
        module: bool,
        update_via_cache: String,
    },
    Update {
        registration: u32,
    },
    Unregister {
        registration: u32,
    },
}

/// Who asked for a job, and hears its result once.
pub(super) struct Resolver {
    asker: Asker,
    request: u32,
}

enum Asker {
    Page(ClientKey),
    Worker(u32),
}

pub(super) enum Settled {
    Registration(u32),
    Unregistered(bool),
}

impl Resolver {
    pub(super) fn page(key: ClientKey, request: u32) -> Self {
        Self {
            asker: Asker::Page(key),
            request,
        }
    }

    pub(super) fn worker(worker: u32, request: u32) -> Self {
        Self {
            asker: Asker::Worker(worker),
            request,
        }
    }

    pub(super) fn settle(self, state: &mut State, result: Result<Settled, RegistrationError>) {
        match self.asker {
            Asker::Page(key) => {
                let reply = match result {
                    Ok(Settled::Registration(id)) => {
                        let record = state.registrations.get(&id);
                        json!({"registration": record.map(|record| state.describe(record))})
                    }
                    Ok(Settled::Unregistered(done)) => json!({"value": done}),
                    Err((name, message)) => json!({"error": {"name": name, "message": message}}),
                };
                state.reply(key, self.request, reply);
            }
            Asker::Worker(worker) => {
                let result = result.map(|settled| match settled {
                    Settled::Registration(_) => Value::Null,
                    Settled::Unregistered(done) => done.into(),
                });
                state.reply_to_worker(worker, self.request, result);
            }
        }
    }
}

impl WorkerServices {
    /// Starts a job once the origin's earlier ones are over. Safe to call with the state locked.
    pub(super) fn queue(&self, origin: String, job: Job, resolver: Option<Resolver>) {
        let turn = {
            let mut jobs = self
                .jobs
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            Arc::clone(jobs.entry(origin.clone()).or_default())
        };
        let services = self.clone();
        // A failed start drops the resolver, and the page's promise stays pending. It only
        // happens when the system has no threads left.
        let _ = std::thread::Builder::new()
            .name("breeze-worker-job".into())
            .spawn(move || {
                let _turn = turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                services.perform(&origin, job, resolver);
            });
    }

    fn unregister(&self, origin: &str, registration: u32, resolver: Option<Resolver>) {
        self.with(|state| {
            let done = state
                .registrations
                .get_mut(&registration)
                .is_some_and(|record| {
                    record.origin == origin && !std::mem::replace(&mut record.unregistered, true)
                });
            state.unsaved |= done;
            if let Some(resolver) = resolver {
                resolver.settle(state, Ok(Settled::Unregistered(done)));
            }
            state.try_clear(registration);
        });
    }

    fn update_newest(
        &self,
        origin: &str,
        registration: u32,
        resolver: &mut Option<Resolver>,
    ) -> Result<(), RegistrationError> {
        let script = self.with(|state| {
            let record = state
                .registrations
                .get(&registration)
                .filter(|record| record.origin == origin && !record.unregistered)?;
            let worker = state.workers.get(&record.newest()?)?;
            Some((worker.url.clone(), worker.module))
        });
        let script =
            script.ok_or(("InvalidStateError", "The registration has no worker".into()))?;
        let client = script.0.clone();
        self.update(origin, registration, &client, script, resolver)
    }

    fn perform(&self, origin: &str, job: Job, mut resolver: Option<Resolver>) {
        let result = match job {
            Job::Unregister { registration } => {
                return self.unregister(origin, registration, resolver);
            }
            Job::Register {
                client,
                url,
                scope,
                module,
                update_via_cache,
            } => self.register(
                origin,
                &client,
                (url, module),
                scope,
                update_via_cache,
                &mut resolver,
            ),
            Job::Update { registration } => self.update_newest(origin, registration, &mut resolver),
        };
        if let Err(error) = result
            && let Some(resolver) = resolver
        {
            self.with(|state| resolver.settle(state, Err(error)));
        }
    }

    fn register(
        &self,
        origin: &str,
        client: &str,
        script: (String, bool),
        scope: String,
        update_via_cache: String,
        resolver: &mut Option<Resolver>,
    ) -> Result<(), RegistrationError> {
        let registration = self.with(|state| {
            let of_origin =
                |record: &&Registration| record.origin == origin && !record.unregistered;
            let existing = state
                .registrations
                .values()
                .filter(of_origin)
                .find(|record| record.scope == scope)
                .map(|record| record.id);
            if let Some(id) = existing {
                let same_worker = state.registrations[&id]
                    .newest()
                    .and_then(|worker| state.workers.get(&worker))
                    .is_some_and(|worker| (&worker.url, worker.module) == (&script.0, script.1));
                let record = state.registrations.get_mut(&id).expect("record is known");
                let same_cache = record.update_via_cache == update_via_cache;
                record.update_via_cache = update_via_cache;
                state.unsaved |= !same_cache;
                if same_worker && same_cache {
                    if let Some(resolver) = resolver.take() {
                        resolver.settle(state, Ok(Settled::Registration(id)));
                    }
                    return Ok(None);
                }
                return Ok(Some(id));
            }
            if state.registrations.values().filter(of_origin).count()
                >= MAX_REGISTRATIONS_PER_ORIGIN
            {
                return Err((
                    "QuotaExceededError",
                    "This site has too many service workers".to_owned(),
                ));
            }
            let id = state.allocate();
            state.registrations.insert(
                id,
                Registration {
                    id,
                    origin: origin.into(),
                    scope,
                    update_via_cache,
                    installing: None,
                    waiting: None,
                    active: None,
                    unregistered: false,
                    checked: Instant::now(),
                },
            );
            Ok(Some(id))
        })?;
        let Some(registration) = registration else {
            return Ok(());
        };
        let result = self.update(origin, registration, client, script, resolver);
        self.with(|state| {
            // A first version that failed leaves nothing behind.
            if state
                .registrations
                .get(&registration)
                .is_some_and(|record| record.newest().is_none())
            {
                state.registrations.remove(&registration);
            }
        });
        result
    }

    /// Starts a worker with the fetched script and waits until it runs.
    fn start_version(
        &self,
        origin: &str,
        registration: u32,
        (url, module): (String, bool),
        script: StoredScript,
    ) -> Result<u32, String> {
        let (started, wait_start) = mpsc::channel();
        let worker = self.with(|state| {
            let kind = WorkerKind::Service { registration };
            let id = state.add_worker(origin, url.clone(), module, kind);
            let record = state.workers.get_mut(&id).expect("worker was just added");
            record.scripts = BTreeMap::from([(url.clone(), Arc::new(script))]);
            if let Err(error) = state.start(self, id) {
                state.workers.remove(&id);
                return Err(error);
            }
            if let Some(run) = state
                .workers
                .get_mut(&id)
                .and_then(|worker| worker.run.as_mut())
            {
                run.on_start.push(started);
            }
            Ok(id)
        })?;
        let running = wait_start
            .recv_timeout(START_WAIT)
            .unwrap_or_else(|_| Err("the service worker took too long to start".into()));
        if let Err(error) = running {
            self.with(|state| state.discard(worker));
            return Err(format!("The service worker could not start: {error}"));
        }
        Ok(worker)
    }

    /// https://w3c.github.io/ServiceWorker/#update-algorithm
    fn update(
        &self,
        origin: &str,
        registration: u32,
        client: &str,
        (url, module): (String, bool),
        resolver: &mut Option<Resolver>,
    ) -> Result<(), RegistrationError> {
        let failure = |message: String| ("TypeError", message);
        let (scope, cached, previous) = self
            .with(|state| {
                let record = state.registrations.get(&registration)?;
                let previous = record
                    .newest()
                    .and_then(|worker| state.workers.get(&worker));
                Some((
                    record.scope.clone(),
                    record.update_via_cache == "all",
                    previous
                        .filter(|worker| worker.url == url && worker.module == module)
                        .map(|worker| worker.scripts.clone()),
                ))
            })
            .ok_or_else(|| failure("The registration is gone".into()))?;
        let script = self
            .fetch_script(client, &url, true, cached)
            .map_err(failure)?;
        let allowed = script
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("service-worker-allowed"))
            .map(|(_, value)| value.as_str());
        if !scope_is_allowed(&url, &scope, allowed) {
            return Err((
                "SecurityError",
                format!("The scope {scope} is outside the path this script may control"),
            ));
        }
        if previous.is_some_and(|previous| self.unchanged(&url, &script, &previous, cached)) {
            self.with(|state| {
                if let Some(resolver) = resolver.take() {
                    resolver.settle(state, Ok(Settled::Registration(registration)));
                }
            });
            return Ok(());
        }

        let worker = self
            .start_version(origin, registration, (url, module), script)
            .map_err(failure)?;
        self.install(registration, worker, resolver);
        Ok(())
    }

    /// https://w3c.github.io/ServiceWorker/#installation-algorithm
    fn install(&self, registration: u32, worker: u32, resolver: &mut Option<Resolver>) {
        let (installed, wait) = mpsc::channel();
        self.with(|state| {
            state.set_state(worker, "installing");
            if let Some(record) = state.registrations.get_mut(&registration) {
                record.installing = Some(worker);
            }
            if let Some(resolver) = resolver.take() {
                resolver.settle(state, Ok(Settled::Registration(registration)));
            }
            state.broadcast(registration, true);
            let event = json!({"type": "install"});
            let _ = state.dispatch(self, worker, EventKind::Install(installed), event);
        });
        // A lost worker drops the sender, or reports a failure.
        let ok = wait.recv_timeout(INSTALL_WAIT).unwrap_or(false);
        self.with(|state| {
            let Some(record) = state.registrations.get_mut(&registration) else {
                state.discard(worker);
                return;
            };
            record.installing = None;
            let replaced = if ok {
                record.waiting.replace(worker)
            } else {
                Some(worker)
            };
            if ok {
                state.set_state(worker, "installed");
                state.unsaved = true;
            }
            state.broadcast(registration, false);
            if let Some(replaced) = replaced {
                state.discard(replaced);
            }
            state.try_activate(self, registration);
            state.try_clear(registration);
        });
    }

    /// Compares a downloaded script, and then its imports, with those of the current version.
    fn unchanged(
        &self,
        url: &str,
        script: &StoredScript,
        previous: &BTreeMap<String, Arc<StoredScript>>,
        cached: bool,
    ) -> bool {
        previous
            .get(url)
            .is_some_and(|known| known.body == script.body)
            && previous
                .iter()
                .filter(|(import, _)| *import != url)
                .all(|(import, known)| {
                    // An import that cannot be fetched now is no reason for a new version.
                    self.fetch_script(url, import, false, cached)
                        .map_or(true, |current| current.body == known.body)
                })
    }
}

impl State {
    fn set_state(&mut self, worker: u32, value: &'static str) {
        if let Some(worker) = self.workers.get_mut(&worker) {
            worker.state = value;
        }
    }
}
