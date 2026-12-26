//! Fetch policy orchestration whose final response body remains incremental.

use super::cache::{CacheCandidate, CachedResponse, cacheable_request, request_forces_validation};
use super::{
    HttpClient, fetch_data_url, is_redirect_status, needs_cors_check, needs_preflight,
    rewrite_redirect_method,
};
use crate::fetch::RequestCache;
use crate::fetch::{
    Body, FetchError, FetchErrorKind, FetchRequest, FetchResponse, FetchUrl, HeaderList,
    RedirectMode, RequestContext, RequestMode, ResponseType, cors_filtered_headers,
    validate_cors_response,
};
use crate::limits::{MAX_FETCH_STREAM_CHUNK_BYTES, MAX_REDIRECTS};
use crate::winhttp::client::{TransportBodyStream, TransportRequest, TransportStreamResponse};
use std::time::Instant;

pub struct StreamingFetchResponse {
    pub response_type: ResponseType,
    pub url_list: Vec<FetchUrl>,
    pub status: u16,
    pub headers: HeaderList,
    body: StreamingBody,
    body_limit: usize,
}

enum StreamingBody {
    Network(Box<NetworkBodyState>),
    Memory {
        bytes: Vec<u8>,
        cursor: usize,
    },
    /// Chunks from somewhere other than the network, each within the fetch chunk limit.
    Supplied(BodySource),
    Empty,
}

/// Returns the next chunk, or `None` at the end.
pub type BodySource = Box<dyn FnMut() -> Result<Option<Vec<u8>>, FetchError> + Send>;

struct NetworkBodyState {
    body: TransportBodyStream,
    candidate: Option<CacheCandidate>,
}

impl StreamingFetchResponse {
    pub fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, FetchError> {
        match &mut self.body {
            StreamingBody::Network(state) => match state.body.next_chunk() {
                Ok(Some(chunk)) => {
                    if let Some(candidate) = &mut state.candidate {
                        candidate.push(&chunk);
                    }
                    Ok(Some(chunk))
                }
                Ok(None) => {
                    if let Some(candidate) = state.candidate.take() {
                        candidate.finish();
                    }
                    Ok(None)
                }
                Err(error) => {
                    state.candidate.take();
                    Err(error)
                }
            },
            StreamingBody::Memory { bytes, cursor } => {
                if *cursor == bytes.len() {
                    return Ok(None);
                }
                let end = cursor
                    .saturating_add(MAX_FETCH_STREAM_CHUNK_BYTES)
                    .min(bytes.len());
                let chunk = bytes[*cursor..end].to_vec();
                *cursor = end;
                Ok(Some(chunk))
            }
            StreamingBody::Supplied(next) => next(),
            StreamingBody::Empty => Ok(None),
        }
    }

    /// A response that a service worker made, or one the browser kept for it.
    pub fn supplied(
        response_type: ResponseType,
        url_list: Vec<FetchUrl>,
        status: u16,
        headers: HeaderList,
        body: Option<BodySource>,
    ) -> Self {
        Self {
            response_type,
            url_list,
            status,
            headers,
            body: body.map_or(StreamingBody::Empty, StreamingBody::Supplied),
            body_limit: crate::limits::MAX_RESPONSE_BODY_BYTES,
        }
    }

    pub fn into_buffered(mut self) -> Result<FetchResponse, FetchError> {
        let mut body = Body::empty(self.body_limit);
        while let Some(chunk) = self.next_chunk()? {
            body.push(&chunk)?;
        }
        Ok(FetchResponse {
            response_type: self.response_type,
            url_list: self.url_list,
            status: self.status,
            headers: self.headers,
            body,
        })
    }

    pub fn from_buffered(response: FetchResponse, body_limit: usize) -> Self {
        Self {
            response_type: response.response_type,
            url_list: response.url_list,
            status: response.status,
            headers: response.headers,
            body: StreamingBody::Memory {
                bytes: response.body.into_bytes(),
                cursor: 0,
            },
            body_limit,
        }
    }
}

impl HttpClient {
    pub fn fetch_stream(
        &self,
        mut request: FetchRequest,
    ) -> Result<StreamingFetchResponse, FetchError> {
        request.validate()?;
        request.signal.check()?;
        check_request_policy(&request, 0)?;
        let body_limit = request.response_body_limit;
        if request.url.is_data() {
            return fetch_data_url(request)
                .map(|response| StreamingFetchResponse::from_buffered(response, body_limit));
        }

        let mut url_list = vec![request.url.clone()];
        for redirect_count in 0..=MAX_REDIRECTS {
            request.signal.check()?;
            check_request_policy(&request, redirect_count)?;
            if needs_cors_check(&request) && request.mode == RequestMode::SameOrigin {
                return Err(FetchError::new(
                    FetchErrorKind::Cors,
                    "cross-origin request blocked by same-origin mode",
                ));
            }
            if needs_preflight(&request) {
                self.run_preflight(&request)?;
            }

            let mut outbound_headers = self.outbound_headers(&request, &url_list)?;
            let eligible = cacheable_request(&request, &outbound_headers);
            let cached = if eligible && request.cache != RequestCache::Reload {
                self.response_cache
                    .lock()
                    .map_err(|_| FetchError::network("response cache lock failed"))?
                    .lookup(&request, &outbound_headers)
            } else {
                None
            };
            if let Some(response) = cached.as_ref() {
                let reuse = match request.cache {
                    RequestCache::Default => {
                        response.fresh() && !request_forces_validation(&request)
                    }
                    RequestCache::ForceCache | RequestCache::OnlyIfCached => {
                        response.fresh() || response.can_serve_stale()
                    }
                    _ => false,
                };
                if reuse {
                    validate_cors_response(&request, &response.headers)?;
                    return Ok(filtered_cached(request, url_list, response.clone()));
                }
                response.add_validator(&mut outbound_headers);
            }
            if request.cache == RequestCache::OnlyIfCached {
                return Err(FetchError::new(
                    FetchErrorKind::Network,
                    "only-if-cached request has no reusable HTTP cache entry",
                ));
            }
            let requested_at = Instant::now();
            let transport = self.send_once_stream(TransportRequest {
                url: &request.url,
                method: &request.method,
                headers: &outbound_headers,
                body: request.body.as_ref(),
                response_body_limit: request.response_body_limit,
                signal: &request.signal,
                cache: request.cache,
            })?;
            self.store_response_cookies(&request, &transport.headers)?;
            if transport.status == 304
                && let Some(previous) = cached
                && previous.has_validator()
                && let Some(revalidated) = previous.revalidated(&transport.headers)
            {
                validate_cors_response(&request, &revalidated.headers)?;
                self.response_cache
                    .lock()
                    .map_err(|_| FetchError::network("response cache lock failed"))?
                    .insert(revalidated.clone());
                return Ok(filtered_cached(request, url_list, revalidated));
            }
            validate_cors_response(&request, &transport.headers)?;

            if is_redirect_status(transport.status)
                && let Some(location) = transport.headers.get("location")
            {
                match request.redirect {
                    RedirectMode::Error => {
                        return Err(FetchError::new(
                            FetchErrorKind::Redirect,
                            "redirect blocked by request redirect mode",
                        ));
                    }
                    RedirectMode::Manual => {
                        return Ok(manual_redirect(request, url_list, transport));
                    }
                    RedirectMode::Follow => {}
                }
                if redirect_count == MAX_REDIRECTS {
                    return Err(FetchError::new(
                        FetchErrorKind::Redirect,
                        format!("redirect limit of {MAX_REDIRECTS} was exceeded"),
                    ));
                }
                let next_url = request.url.resolve(location)?;
                if !request.url.origin().is_same_origin(&next_url.origin()) {
                    request.headers.remove("authorization");
                }
                rewrite_redirect_method(&mut request, transport.status);
                request.url = next_url.clone();
                url_list.push(next_url);
                continue;
            }

            let candidate = CacheCandidate::new(
                self.response_cache.clone(),
                &request,
                &outbound_headers,
                transport.status,
                &transport.headers,
                requested_at,
            );
            return Ok(filtered(request, url_list, transport, candidate));
        }
        unreachable!("the bounded redirect loop always returns")
    }
}

fn check_request_policy(request: &FetchRequest, redirects: usize) -> Result<(), FetchError> {
    if request.context == RequestContext::Prefetch {
        // An empty-destination prefetch is blockable mixed content. This check also runs for
        // each redirect target, before a request can reach an insecure network endpoint.
        // https://w3c.github.io/webappsec-mixed-content/#category-blockable
        if !request.url.is_data()
            && request
                .origin
                .as_ref()
                .is_some_and(|origin| origin.is_potentially_trustworthy())
            && !request.url.origin().is_potentially_trustworthy()
        {
            return Err(FetchError::new(
                FetchErrorKind::Network,
                "Mixed content blocked prefetch",
            ));
        }
        // Resource hints use CSP3's source-list union, not `connect-src` (the empty Fetch
        // destination's ordinary directive). Check every redirect target before dispatch.
        if request.url.is_data() || !request.policy.allows_resource_hint(request.url.as_str()) {
            return Err(FetchError::new(
                FetchErrorKind::Network,
                "Content Security Policy blocked prefetch",
            ));
        }
        return Ok(());
    }
    request.policy.check_request_with_script(
        request.destination,
        request.url.as_str(),
        redirects,
        request.script_source.as_ref(),
    )
}

fn manual_redirect(
    request: FetchRequest,
    url_list: Vec<FetchUrl>,
    transport: TransportStreamResponse,
) -> StreamingFetchResponse {
    if request.context == RequestContext::Script {
        return StreamingFetchResponse {
            response_type: ResponseType::OpaqueRedirect,
            url_list,
            status: 0,
            headers: HeaderList::new(),
            body: StreamingBody::Empty,
            body_limit: request.response_body_limit,
        };
    }
    StreamingFetchResponse {
        response_type: ResponseType::Basic,
        url_list,
        status: transport.status,
        headers: transport.headers,
        body: StreamingBody::Network(Box::new(NetworkBodyState {
            body: transport.body,
            candidate: None,
        })),
        body_limit: request.response_body_limit,
    }
}

fn filtered(
    request: FetchRequest,
    url_list: Vec<FetchUrl>,
    transport: TransportStreamResponse,
    candidate: Option<CacheCandidate>,
) -> StreamingFetchResponse {
    let cross_origin = needs_cors_check(&request);
    if request.context == RequestContext::Script
        && cross_origin
        && request.mode == RequestMode::NoCors
    {
        return StreamingFetchResponse {
            response_type: ResponseType::Opaque,
            url_list,
            status: 0,
            headers: HeaderList::new(),
            body: StreamingBody::Empty,
            body_limit: request.response_body_limit,
        };
    }
    let response_type = if request.context == RequestContext::Script && cross_origin {
        ResponseType::Cors
    } else {
        ResponseType::Basic
    };
    let headers = if request.context == RequestContext::Script {
        cors_filtered_headers(&transport.headers, &request)
    } else {
        transport.headers
    };
    StreamingFetchResponse {
        response_type,
        url_list,
        status: transport.status,
        headers,
        body: StreamingBody::Network(Box::new(NetworkBodyState {
            body: transport.body,
            candidate,
        })),
        body_limit: request.response_body_limit,
    }
}

fn filtered_cached(
    request: FetchRequest,
    url_list: Vec<FetchUrl>,
    response: CachedResponse,
) -> StreamingFetchResponse {
    let cross_origin = needs_cors_check(&request);
    if request.context == RequestContext::Script
        && cross_origin
        && request.mode == RequestMode::NoCors
    {
        return StreamingFetchResponse {
            response_type: ResponseType::Opaque,
            url_list,
            status: 0,
            headers: HeaderList::new(),
            body: StreamingBody::Empty,
            body_limit: request.response_body_limit,
        };
    }
    let response_type = if request.context == RequestContext::Script && cross_origin {
        ResponseType::Cors
    } else {
        ResponseType::Basic
    };
    let headers = response.response_headers();
    let headers = if request.context == RequestContext::Script {
        cors_filtered_headers(&headers, &request)
    } else {
        headers
    };
    StreamingFetchResponse {
        response_type,
        url_list,
        status: response.status,
        headers,
        body: StreamingBody::Memory {
            bytes: response.body,
            cursor: 0,
        },
        body_limit: request.response_body_limit,
    }
}
