//! Shared workers and service workers. Both serve several pages and outlive each of them, so the
//! browser process owns them, and runs them in one hidden sandboxed process per origin.
//!
//! See `docs/service-workers.md` for the whole path of a message and of a request.

mod dispatch;
mod fetch;
mod host;
mod jobs;
mod lifecycle;
mod messages;
mod pages;
mod scripts;
mod state;
mod upkeep;
mod workers;

pub(super) use fetch::Interceptor;

use super::browser_app::TabMessageRouter;
use super::renderer_fetch::DatabaseWorker;
use better_web_browser::branding::UserAgentMode;
use better_web_browser::renderer_budget::RendererBudget;
use better_web_browser::renderer_protocol::DocumentId;
use better_web_browser::service_worker::{RegistrationStore, StoredRegistration};
use better_web_browser::winhttp::HttpClient;
use state::State;
use std::collections::HashMap;
use std::ops::Deref;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub(super) struct WorkerServices(Arc<Shared>);

pub(super) struct Shared {
    state: Mutex<State>,
    store: RegistrationStore,
    /// Registering, updating and unregistering happen one at a time within an origin.
    jobs: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    http: Arc<HttpClient>,
    database: Arc<DatabaseWorker>,
    router: TabMessageRouter,
    user_agent_mode: UserAgentMode,
    memory_budget: RendererBudget,
}

impl Deref for WorkerServices {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.0
    }
}

impl WorkerServices {
    pub(super) fn open(
        profile: &Path,
        http: Arc<HttpClient>,
        database: Arc<DatabaseWorker>,
        router: TabMessageRouter,
        user_agent_mode: UserAgentMode,
        memory_budget: RendererBudget,
    ) -> Self {
        let store = RegistrationStore::new(profile.join("service-workers.json"));
        let mut state = State::default();
        for registration in store.load() {
            state.restore(registration);
        }
        Self(Arc::new(Shared {
            state: Mutex::new(state),
            store,
            jobs: Mutex::default(),
            http,
            database,
            router,
            user_agent_mode,
            memory_budget,
        }))
    }

    /// The document that every hidden process has.
    fn host_document() -> DocumentId {
        DocumentId::new(1).expect("a nonzero document number")
    }

    /// Runs one step on the state, then saves the registrations if it changed them.
    fn with<R>(&self, step: impl FnOnce(&mut State) -> R) -> R {
        let lock = || {
            self.state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        let (result, unsaved) = {
            let mut state = lock();
            let result = step(&mut state);
            (result, std::mem::take(&mut state.unsaved))
        };
        if unsaved {
            let snapshot = || -> Vec<StoredRegistration> { lock().stored() };
            if let Err(error) = self.store.save(snapshot) {
                eprintln!("{error}");
            }
        }
        result
    }
}
