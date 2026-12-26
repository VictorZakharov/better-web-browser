//! The hidden process that runs one origin's shared and service workers.
//!
//! It is an ordinary sandboxed renderer with an empty document. A thread here plays the part a
//! tab plays for a page: it serves the process's requests and advances its clock.

use super::super::renderer_fetch::{self, RendererFetchRegistry, RendererWebSocketRegistry};

use super::super::tabs::TabId;
use super::WorkerServices;
use super::messages::FromWorker;
use better_web_browser::fetch::FetchController;
use better_web_browser::renderer_process::{
    RendererEvent, RendererLaunchOptions, RendererSession, WorkerServiceSink,
};
use better_web_browser::renderer_protocol::{
    BrowsingContextId, DocumentId, DocumentStart, DocumentState, PresentedViewport,
    WORKER_THREAD_TARGET, WorkerServiceRequest,
};
use better_web_browser::storage::StorageAreaSnapshot;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BLANK_DOCUMENT: &[u8] = b"<!doctype html><title>Workers</title>";
/// How long to wait for events: right after activity, and in a quiet process.
const BUSY_WAIT: Duration = Duration::from_millis(5);
const QUIET_WAIT: Duration = Duration::from_millis(250);
const BUSY_PERIOD: Duration = Duration::from_secs(1);

pub(super) struct Host {
    pub(super) tab: TabId,
    outbox: Mutex<Outbox>,
    stopping: AtomicBool,
}

enum Outbox {
    /// The process is starting. It would drop messages for a document it does not have yet.
    Starting(Vec<(u32, String)>),
    Ready(WorkerServiceSink),
    Closed,
}

impl Host {
    /// Starts the process on a thread of its own.
    pub(super) fn spawn(services: WorkerServices, origin: String) -> Result<Arc<Self>, String> {
        let host = Arc::new(Self {
            tab: TabId::allocate(),
            outbox: Mutex::new(Outbox::Starting(Vec::new())),
            stopping: AtomicBool::new(false),
        });
        let running = Arc::clone(&host);
        std::thread::Builder::new()
            .name(format!("breeze-worker-host-{}", host.tab.get()))
            .spawn(move || {
                let result = running.run(&services, &origin);
                *running.outbox() = Outbox::Closed;
                services.host_ended(&origin, &running, result.err());
            })
            .map_err(|error| format!("start worker host: {error}"))?;
        Ok(host)
    }

    fn outbox(&self) -> std::sync::MutexGuard<'_, Outbox> {
        self.outbox
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Queues a message for one worker run. False means that it will never arrive.
    pub(super) fn send(&self, run: u32, payload: String) -> bool {
        match &mut *self.outbox() {
            Outbox::Starting(messages) => {
                messages.push((run, payload));
                true
            }
            Outbox::Ready(sink) => sink.try_send(run | WORKER_THREAD_TARGET, payload).is_ok(),
            Outbox::Closed => false,
        }
    }

    pub(super) fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
    }

    fn run(&self, services: &WorkerServices, origin: &str) -> Result<(), String> {
        let document = DocumentId::new(1).map_err(|error| error.to_string())?;
        let url = format!("{origin}/");
        let mut options = RendererLaunchOptions::current_executable()?;
        options.user_agent_mode = services.user_agent_mode;
        options.memory_budget = services.memory_budget;
        options.enable_media = false;
        options.silent_audio = true;
        options.browsing_context =
            BrowsingContextId::new(self.tab.get()).map_err(|error| error.to_string())?;
        let session = RendererSession::launch(options)?;
        let fetches = RendererFetchRegistry::default();
        fetches.install_root(document, &url, Default::default(), false)?;
        session.load_document(
            blank_start(document, &url),
            DocumentState {
                cookie_version: 1,
                cookie_header: String::new(),
                local_storage: StorageAreaSnapshot::empty(),
                session_storage: StorageAreaSnapshot::empty(),
            },
            BLANK_DOCUMENT.to_vec(),
        )?;
        let mut turn = Turn {
            host: self,
            services,
            session: &session,
            document,
            url: &url,
            fetches,
            sockets: RendererWebSocketRegistry::default(),
            network: FetchController::new(),
            advanced: Instant::now(),
            advancing: false,
            active: Instant::now(),
            ready: false,
        };
        let result = turn.serve();
        turn.network.abort();
        turn.sockets.cancel_all();
        services.database.retire_tab(self.tab);
        let _ = session.terminate();
        result
    }
}

struct Turn<'a> {
    host: &'a Host,
    services: &'a WorkerServices,
    session: &'a RendererSession,
    document: DocumentId,
    url: &'a str,
    fetches: RendererFetchRegistry,
    sockets: RendererWebSocketRegistry,
    network: FetchController,
    advanced: Instant,
    advancing: bool,
    active: Instant,
    ready: bool,
}

impl Turn<'_> {
    fn serve(&mut self) -> Result<(), String> {
        loop {
            if self.host.stopping.load(Ordering::Acquire) {
                return Ok(());
            }
            let busy = !self.ready || self.active.elapsed() < BUSY_PERIOD;
            let wait = if busy { BUSY_WAIT } else { QUIET_WAIT };
            // An error is only a timeout: a lost process reports its exit as an event.
            let mut advance = match self.session.wait_for_event(wait) {
                Ok(event) => self.handle(event)?,
                Err(_) => false,
            };
            while let Some(event) = self.session.try_event()? {
                advance |= self.handle(event)?;
            }
            self.session.finish_event_drain();
            self.advance_clock(advance, wait)?;
        }
    }

    fn advance_clock(&mut self, advance: bool, wait: Duration) -> Result<(), String> {
        if self.ready && !self.advancing && (advance || self.advanced.elapsed() >= wait) {
            let elapsed = self.advanced.elapsed();
            self.advanced = Instant::now();
            self.advancing = true;
            self.session.advance_time(self.document, elapsed, 1)?;
        }
        Ok(())
    }

    /// Returns whether the process should take another turn at once.
    fn handle(&mut self, event: RendererEvent) -> Result<bool, String> {
        match event {
            RendererEvent::RuntimeUpdate(update) => {
                self.advancing &= !update.clock_advanced;
                self.open();
            }
            RendererEvent::Presentation(presentation) => {
                self.advancing &= !presentation.clock_advanced;
                self.open();
            }
            RendererEvent::FetchBatch { requests, .. } => self.fetch(requests)?,
            RendererEvent::FetchAbort { request_id, .. } => {
                self.fetches.abort(self.document, request_id);
            }
            RendererEvent::DatabaseCommand(command) => {
                self.active = Instant::now();
                renderer_fetch::submit_database_command(
                    &self.services.database,
                    self.host.tab,
                    self.url,
                    &self.fetches,
                    self.session.database_event_sink(self.document),
                    command,
                );
            }
            RendererEvent::WebSocketCommand(command) => {
                renderer_fetch::submit_websocket_command(
                    &self.sockets,
                    &self.fetches,
                    self.url,
                    Arc::clone(&self.services.http),
                    self.network.signal(),
                    self.session.websocket_event_sink(self.document),
                    command,
                );
            }
            RendererEvent::WorkerServiceRequest(request) => return Ok(self.worker_request(request)),
            RendererEvent::DocumentFailed { detail, .. } => return Err(detail),
            RendererEvent::Unresponsive => {
                return Err("the worker process stopped responding".into());
            }
            RendererEvent::Exited(exit) => {
                return Err(format!("the worker process exited: {:?}", exit.reason));
            }
            // The rest needs a visible page, which these workers do not have.
            _ => {}
        }
        Ok(false)
    }

    fn fetch(
        &mut self,
        requests: Vec<better_web_browser::renderer_protocol::RendererFetchRequest>,
    ) -> Result<(), String> {
        self.active = Instant::now();
        renderer_fetch::spawn_fetch_batch(renderer_fetch::RendererFetchBatch {
            tab_id: self.host.tab,
            document: self.document,
            document_url: self.url.into(),
            requests,
            client: Arc::clone(&self.services.http),
            signal: self.network.signal(),
            registry: self.fetches.clone(),
            sink: self.session.fetch_response_sink(self.document),
            tab_router: self.services.router.clone(),
            services: self.services.clone(),
        })?;
        Ok(())
    }

    fn worker_request(&mut self, request: WorkerServiceRequest) -> bool {
        self.active = Instant::now();
        let Ok(message) = serde_json::from_str::<FromWorker>(&request.payload) else {
            return false;
        };
        if matches!(message, FromWorker::Wake) {
            return true;
        }
        if request.source & WORKER_THREAD_TARGET != 0 {
            let run = request.source & !WORKER_THREAD_TARGET;
            self.services.worker_message(self.host, run, message);
        }
        false
    }

    /// The document exists, so messages for it are delivered from now on.
    fn open(&mut self) {
        if self.ready {
            return;
        }
        self.ready = true;
        self.active = Instant::now();
        let sink = self.session.worker_service_sink(self.document);
        let mut outbox = self.host.outbox();
        if let Outbox::Starting(messages) = &mut *outbox {
            for (run, payload) in messages.drain(..) {
                let _ = sink.try_send(run | WORKER_THREAD_TARGET, payload);
            }
            *outbox = Outbox::Ready(sink);
        }
    }
}

fn blank_start(document: DocumentId, url: &str) -> DocumentStart {
    DocumentStart {
        document,
        url: url.into(),
        status: 200,
        content_type: "text/html; charset=utf-8".into(),
        csp_policies: Vec::new(),
        diagnostic_selectors: Vec::new(),
        body_length: BLANK_DOCUMENT.len() as u32,
        history_length: 1,
        history_index: 0,
        history_state: None,
        scroll_restoration: Default::default(),
        viewport: PresentedViewport {
            width: 640.0,
            overflow_width: 640.0,
            height: 480.0,
            style_width: 640.0,
            dpi: 96,
            prefers_dark_color_scheme: false,
            refresh_rate: Default::default(),
        },
        prefers_dark_color_scheme: false,
        notification_permission: Default::default(),
        service_worker_controller: String::new(),
    }
}
