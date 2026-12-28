//! Resumable response bodies: backpressure never occupies a network scheduling slot.
use super::*;
use scheduler::Step;
mod hints;

pub(super) enum Job {
    Request(Box<RendererFetchRequest>, FetchSignal),
    Keepalive(Box<keepalive::Prepared>, FetchSignal),
    Body(Box<BodyJob>),
}

pub(super) struct BodyJob {
    id: u64,
    response: winhttp::StreamingFetchResponse,
    total: u32,
    pending: Option<TransferChunk>,
    /// When the network delivered the response head, before it was handed to the renderer.
    received: std::time::Instant,
    _keepalive_permit: Option<keepalive::Permit>,
}

impl Job {
    pub(super) fn id(&self) -> u64 {
        match self {
            Self::Request(request, _) => request.head.request_id,
            Self::Keepalive(prepared, _) => prepared.id,
            Self::Body(body) => body.id,
        }
    }

    pub(super) fn started(&self) -> bool {
        matches!(self, Self::Body(_))
    }

    pub(super) fn received(&self) -> Option<std::time::Instant> {
        match self {
            Self::Body(body) => Some(body.received),
            _ => None,
        }
    }

    pub(super) fn step(
        self,
        client: &winhttp::HttpClient,
        sink: &FetchResponseSink,
        document: DocumentId,
        document_url: &str,
        registry: &RendererFetchRegistry,
    ) -> Step<Self> {
        match self {
            Self::Request(request, signal) => start(
                *request,
                signal,
                client,
                sink,
                document,
                document_url,
                registry,
            ),
            Self::Keepalive(prepared, signal) => start_keepalive(*prepared, signal, client, sink),
            Self::Body(mut body) => match body.advance(sink) {
                Ok(true) => Step::Ready(Self::Body(body)),
                Ok(false) => Step::Parked(Self::Body(body)),
                Err(()) => Step::Done(u64::from(body.total)),
            },
        }
    }
}

fn start(
    request: RendererFetchRequest,
    signal: FetchSignal,
    client: &winhttp::HttpClient,
    sink: &FetchResponseSink,
    document: DocumentId,
    document_url: &str,
    registry: &RendererFetchRegistry,
) -> Step<Job> {
    let id = request.head.request_id;
    if request.head.initiator == FetchInitiator::NetworkHint {
        return hints::resolve_network_hint(request, signal, client, sink, document, registry);
    }
    let target = request.head.resulting_client;
    let child_navigation = request.head.initiator == FetchInitiator::ChildNavigation;
    let response = match request_response(request, signal, client, document, document_url, registry)
    {
        Ok(response) => response,
        Err(error) => {
            let _ = send_failure(sink, id, &error);
            return Step::Done(0);
        }
    };
    // A final response head establishes the child client before streamed parser
    // scripts can request subresources. Waiting for body EOF would race those requests.
    if target.id != 0 {
        let url = response
            .url_list
            .last()
            .expect("Fetch response URL")
            .as_str();
        let result = registry
            .clients
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .commit(document, target, url, &response.headers);
        if let Err(error) = result {
            let _ = send_failure(sink, id, &error);
            return Step::Done(0);
        }
        if let Some(interceptor) = &registry.interceptor {
            interceptor.client_created(document, target, url, child_navigation);
        }
    }
    begin_body(id, response, sink, None)
}

/// Sends one document's request on behalf of its client, or lets its service worker answer.
fn request_response(
    request: RendererFetchRequest,
    signal: FetchSignal,
    client: &winhttp::HttpClient,
    document: DocumentId,
    document_url: &str,
    registry: &RendererFetchRegistry,
) -> Result<winhttp::StreamingFetchResponse, FetchError> {
    request
        .validate()
        .map_err(|error| FetchError::new(FetchErrorKind::InvalidRequest, error.to_string()))?;
    validate_document_identity(document, request.head.document)?;
    let (source, target) = (request.head.client, request.head.resulting_client);
    let (owner, policy) = admit_client(&request.head, document, document_url, registry)?;
    let mut request = reconstruct(&owner.url, request)?;
    let creator_origin = owner.origin.clone();
    let worker_entry = request.destination == RequestDestination::Worker;
    request.origin = Some(owner.origin);
    request.policy = policy;
    // A service worker sees the upgraded URL as well.
    request.upgrade_insecure_url()?;
    let answer = registry
        .interceptor
        .as_ref()
        .and_then(|interceptor| interceptor.answer(document, source, target, &request, &signal));
    let response = match answer {
        Some(answer) => answer?,
        None => client.fetch_stream(request.with_signal(signal))?,
    };
    if worker_entry && !answered_by_origin(&response, &creator_origin) {
        return Err(FetchError::new(
            FetchErrorKind::InvalidRequest,
            "Worker entry redirect changed origin",
        ));
    }
    Ok(response)
}

fn answered_by_origin(
    response: &winhttp::StreamingFetchResponse,
    origin: &better_web_browser::fetch::Origin,
) -> bool {
    response
        .url_list
        .last()
        .is_some_and(|url| url.origin().is_same_origin(origin))
}

/// Returns the requesting client and the policy that its request has to follow.
fn admit_client(
    head: &better_web_browser::renderer_protocol::FetchRequestHead,
    document: DocumentId,
    document_url: &str,
    registry: &RendererFetchRegistry,
) -> Result<
    (
        RendererFetchClient,
        Arc<better_web_browser::fetch::csp::PolicyContainer>,
    ),
    FetchError,
> {
    let mut clients = registry
        .clients
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let owner = clients.resolve(document, document_url, head.client)?;
    let policy = if head.initiator == FetchInitiator::ChildNavigation {
        clients
            .resolve(document, document_url, head.embedding_client)?
            .policy
    } else {
        owner.policy.clone()
    };
    clients.reserve(document, head)?;
    Ok((owner, policy))
}

fn start_keepalive(
    prepared: keepalive::Prepared,
    signal: FetchSignal,
    client: &winhttp::HttpClient,
    sink: &FetchResponseSink,
) -> Step<Job> {
    let keepalive::Prepared {
        id,
        request,
        permit,
    } = prepared;
    match client.fetch_stream(request.with_signal(signal)) {
        Ok(response) => begin_body(id, response, sink, Some(permit)),
        Err(error) => {
            let _ = send_failure(sink, id, &error);
            Step::Done(0)
        }
    }
}

fn begin_body(
    id: u64,
    response: winhttp::StreamingFetchResponse,
    sink: &FetchResponseSink,
    permit: Option<keepalive::Permit>,
) -> Step<Job> {
    let received = std::time::Instant::now();
    let head = FetchResponseHead {
        request_id: id,
        result: FetchResponseResult::Success {
            response_type: response_type(response.response_type),
            urls: response
                .url_list
                .iter()
                .map(|url| url.as_str().to_string())
                .collect(),
            status: response.status,
            headers: response
                .headers
                .iter()
                .map(|header| (header.name().to_string(), header.value().to_string()))
                .collect(),
        },
    };
    if sink.start(head).is_err() {
        return Step::Done(0);
    }
    Step::Ready(Job::Body(Box::new(BodyJob {
        id,
        response,
        total: 0,
        pending: None,
        received,
        _keepalive_permit: permit,
    })))
}

impl BodyJob {
    fn advance(&mut self, sink: &FetchResponseSink) -> Result<bool, ()> {
        if self.pending.is_none() {
            match sink.has_chunk_capacity(self.id) {
                Ok(false) => return Ok(false),
                Err(_) => return self.cancel(sink),
                Ok(true) => {}
            }
            match self.response.next_chunk() {
                Ok(Some(bytes)) => {
                    self.pending = Some(TransferChunk {
                        transfer_id: self.id,
                        offset: self.total,
                        bytes,
                    })
                }
                Ok(None) => {
                    let _ = sink.end(self.id, self.total);
                    return Err(());
                }
                Err(error) => {
                    let _ = sink.abort(self.id, wire_error(&error));
                    return Err(());
                }
            }
        }
        let chunk = self.pending.take().unwrap();
        let length = chunk.bytes.len() as u32;
        match sink.try_chunk(chunk) {
            Ok(Some(chunk)) => {
                self.pending = Some(chunk);
                Ok(false)
            }
            Ok(None) => {
                self.total += length;
                Ok(true)
            }
            Err(_) => self.cancel(sink),
        }
    }

    fn cancel(&self, sink: &FetchResponseSink) -> Result<bool, ()> {
        let _ = sink.abort(
            self.id,
            BrowserFetchError {
                kind: BrowserFetchErrorKind::Aborted,
                message: "Fetch response was cancelled or retired".into(),
            },
        );
        Err(())
    }
}
