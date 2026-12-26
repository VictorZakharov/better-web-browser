//! Requests that a service worker answers instead of the network.
//! https://w3c.github.io/ServiceWorker/#handle-fetch

mod answer;
mod request;

use super::super::tabs::TabId;
use super::WorkerServices;
use super::lifecycle::random_id;
use super::messages::ResponseHead;
use super::state::{ClientKey, ClientKind, EventKind};
use better_web_browser::fetch::{
    FetchError, FetchErrorKind, FetchRequest, FetchSignal, HeaderList, Origin, RedirectMode,
    RequestClient, RequestContext, RequestMode, ResponseType,
};
use better_web_browser::renderer_protocol::{DocumentId, MAX_WORKER_SERVICE_PAYLOAD_BYTES};
use better_web_browser::winhttp::{HttpClient, StreamingFetchResponse};
use request::describe;
use serde_json::json;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How often a waiting request looks whether its page still wants it.
const CANCELLATION_INTERVAL: Duration = Duration::from_millis(50);
/// How long after opening a page its service worker is checked for a new version.
const UPDATE_DELAY: Duration = Duration::from_secs(1);
const MAX_OPAQUE_RESPONSES: usize = 128;
/// The header that names a kept response. `network_types.js` reads it.
const OPAQUE_TOKEN: &str = "x-breeze-opaque-response";

pub(super) enum FetchReply {
    Head(ResponseHead),
    Chunk(Vec<u8>),
    End,
    Fallback,
    Failed(String),
}

type Answer = Result<StreamingFetchResponse, FetchError>;

/// Looks at every request of one tab's documents before it reaches the network.
#[derive(Clone)]
pub(in crate::windows_app) struct Interceptor {
    services: WorkerServices,
    tab: TabId,
}

impl Interceptor {
    pub(in crate::windows_app) fn new(services: WorkerServices, tab: TabId) -> Self {
        Self { services, tab }
    }

    /// `None` leaves the request to the network.
    pub(in crate::windows_app) fn answer(
        &self,
        document: DocumentId,
        client: RequestClient,
        resulting: RequestClient,
        request: &FetchRequest,
        signal: &FetchSignal,
    ) -> Option<Answer> {
        let services = &self.services;
        if request.context == RequestContext::WorkerScript {
            let worker = if resulting.id == 0 {
                client.id
            } else {
                resulting.id
            };
            if let Some(script) = services.worker_script(self.tab, worker, request) {
                return Some(script);
            }
        }
        let key = |id| (self.tab, document, id);
        // A frame or a worker belongs to the registration that covers its own address.
        let target = (resulting.id != 0).then(|| key(resulting.id));
        if !client.opaque
            && !resulting.opaque
            && let Some(asked) = services.ask(Some(key(client.id)), target, request, signal)
        {
            return services.conclude(asked, request, signal, &services.http);
        }
        services.keep_opaque(self.tab, document, client, request, signal)
    }

    /// A frame's or a worker's response has arrived, so its client exists.
    pub(in crate::windows_app) fn client_created(
        &self,
        document: DocumentId,
        client: RequestClient,
        url: &str,
        frame: bool,
    ) {
        let origin = Origin::parse(url)
            .ok()
            .filter(|_| !client.opaque)
            .map(|origin| origin.serialize());
        let kind = if frame {
            ClientKind::Frame
        } else {
            ClientKind::Worker
        };
        let key = (self.tab, document, client.id);
        self.services.with(|state| {
            // The hidden process's own workers are known already.
            if !state.hosts.values().any(|host| host.tab == self.tab) {
                state.add_client(key, url.into(), origin, kind, None);
            }
        });
    }
}

/// A request that a service worker has received.
struct Asked {
    services: WorkerServices,
    event: u32,
    worker: u32,
    replies: mpsc::Receiver<FetchReply>,
    signal: FetchSignal,
    /// For a tab's navigation: how many redirects by workers came before it.
    navigation: Option<(TabId, usize)>,
    finished: bool,
}

impl Drop for Asked {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.services.with(|state| {
            if state.events.contains_key(&self.event) {
                let abort = json!({"type": "abort", "event": self.event}).to_string();
                state.post(self.worker, abort);
                state.finish_event(self.event, true);
            }
        });
    }
}

impl Asked {
    fn next(&mut self) -> Result<FetchReply, FetchError> {
        loop {
            self.signal.check()?;
            match self.replies.recv_timeout(CANCELLATION_INTERVAL) {
                Ok(reply) => {
                    self.finished = !matches!(reply, FetchReply::Head(_) | FetchReply::Chunk(_));
                    return Ok(reply);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.finished = true;
                    return Err(network("the service worker stopped"));
                }
            }
        }
    }
}

impl WorkerServices {
    /// Fetches a top-level document through the service worker that covers its address.
    pub(in crate::windows_app) fn navigate(
        &self,
        tab: TabId,
        request: &FetchRequest,
        client: &HttpClient,
    ) -> Option<Answer> {
        self.navigate_after(tab, request, client, 0)
    }

    fn navigate_after(
        &self,
        tab: TabId,
        request: &FetchRequest,
        client: &HttpClient,
        redirects: usize,
    ) -> Option<Answer> {
        self.with(|state| state.navigations.remove(&tab));
        let key = (tab, Self::host_document(), u64::MAX);
        let asked = self.ask(None, Some(key), request, &request.signal);
        self.with(|state| {
            // The document gets the identifier that the worker has seen.
            if let Some(id) = state.reserved.remove(&key) {
                state.navigations.insert(tab, id);
            }
        });
        let mut asked = asked?;
        asked.navigation = Some((tab, redirects));
        self.conclude(asked, request, &request.signal, client)
    }

    /// Sends a request to the service worker responsible for it, if there is one that listens.
    /// `target` is the client that the response will create.
    fn ask(
        &self,
        source: Option<ClientKey>,
        target: Option<ClientKey>,
        request: &FetchRequest,
        signal: &FetchSignal,
    ) -> Option<Asked> {
        let origin = request.url.origin();
        let url = request.url.as_str();
        if !url.starts_with("http") || request.context == RequestContext::Prefetch {
            return None;
        }
        let replies = self.with(|state| {
            let registration = match target {
                Some(_) if origin.is_potentially_trustworthy() => {
                    let found = state.match_registration(&origin.serialize(), url)?;
                    state.try_activate(self, found);
                    state.updates.push((Instant::now() + UPDATE_DELAY, found));
                    self.keep_up(state);
                    found
                }
                Some(_) => return None,
                None => state.clients.get(&source?)?.controller?,
            };
            let worker = state.active_worker(Some(registration))?;
            if !state.workers.get(&worker)?.handles_fetch {
                return None;
            }
            let payload = json!({
                "type": "fetch",
                "client": source.and_then(|key| state.clients.get(&key))
                    .map_or("", |client| client.id.as_str()),
                "resultingClient": target.map_or(String::new(), |key| state.reserve(key)),
                "request": describe(request, target.is_some_and(|key| key.2 == u64::MAX)),
            });
            // Script can still upload something this large. Its worker just does not see it.
            if payload.to_string().len() + 32 > MAX_WORKER_SERVICE_PAYLOAD_BYTES {
                return None;
            }
            let (sender, replies) = mpsc::channel();
            let kind = EventKind::Fetch {
                replies: sender,
                remaining: 2,
            };
            let event = state.dispatch(self, worker, kind, payload).ok()?;
            Some((event, worker, replies))
        });
        let (event, worker, replies) = replies?;
        Some(Asked {
            services: self.clone(),
            event,
            worker,
            replies,
            signal: signal.clone(),
            navigation: None,
            finished: false,
        })
    }

    /// Waits for the worker's decision and turns it into a response.
    fn conclude(
        &self,
        mut asked: Asked,
        request: &FetchRequest,
        signal: &FetchSignal,
        client: &HttpClient,
    ) -> Option<Answer> {
        // A worker cannot answer what the page's own policy forbids.
        if request.mode != RequestMode::Navigate
            && let Err(error) = request.policy.check_request_with_script(
                request.destination,
                request.url.as_str(),
                0,
                request.script_source.as_ref(),
            )
        {
            return Some(Err(error));
        }
        let head = match asked.next() {
            Ok(FetchReply::Head(head)) => head,
            Ok(FetchReply::Fallback) => return None,
            Ok(FetchReply::Failed(message)) => {
                return Some(Err(network(&format!(
                    "the service worker failed: {message}"
                ))));
            }
            Ok(_) => return Some(Err(network("the service worker sent no response"))),
            Err(error) => return Some(Err(error)),
        };
        if head.response_type.starts_with("opaque") {
            asked.finished = true;
        }
        self.respond(asked, head, request, signal, client)
    }

    /// Fetches what a service worker may pass on but not read. The content stays here, and the
    /// worker gets a token for it.
    fn keep_opaque(
        &self,
        tab: TabId,
        document: DocumentId,
        client: RequestClient,
        request: &FetchRequest,
        signal: &FetchSignal,
    ) -> Option<Answer> {
        let foreign = request
            .origin
            .as_ref()
            .is_some_and(|origin| !origin.is_same_origin(&request.url.origin()));
        if !foreign
            || request.mode != RequestMode::NoCors
            || request.context != RequestContext::Script
            || request.redirect != RedirectMode::Follow
            || document != Self::host_document()
        {
            return None;
        }
        self.with(|state| {
            let service = state.workers.values().any(|worker| {
                matches!(worker.kind, super::state::WorkerKind::Service { .. })
                    && worker.run.as_ref().is_some_and(|run| {
                        run.host.tab == tab && super::state::run_client(run.id) == client.id
                    })
            });
            service.then_some(())
        })?;
        let mut open = request.clone().with_signal(signal.clone());
        open.context = RequestContext::Subresource;
        let response = match self.http.fetch_stream(open) {
            Ok(response) => response,
            Err(error) => return Some(Err(error)),
        };
        let mut headers = HeaderList::new();
        let token = self.with(|state| {
            let token = random_id();
            if state.opaque_responses.len() >= MAX_OPAQUE_RESPONSES {
                return None;
            }
            state
                .opaque_responses
                .insert(token.clone(), (Instant::now(), response));
            self.keep_up(state);
            Some(token)
        });
        if let Some(token) = token {
            let _ = headers.append(OPAQUE_TOKEN, &token);
        }
        Some(Ok(StreamingFetchResponse::supplied(
            ResponseType::Opaque,
            vec![request.url.clone()],
            0,
            headers,
            None,
        )))
    }
}

fn network(message: &str) -> FetchError {
    FetchError::new(FetchErrorKind::Network, message)
}
