//! Fetch policy orchestration whose final response body remains incremental.

mod filter;

use self::filter::{filtered, filtered_cached, manual_redirect};
use super::cache::{CacheCandidate, CachedResponse, cacheable_request, request_forces_validation};
use super::{
    HttpClient, fetch_data_url, is_redirect_status, needs_cors_check, needs_preflight,
    rewrite_redirect_method,
};
use crate::fetch::RequestCache;
use crate::fetch::{
    Body, FetchError, FetchErrorKind, FetchRequest, FetchResponse, FetchUrl, HeaderList,
    RedirectMode, RequestContext, RequestMode, ResponseType, validate_cors_response,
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
        request.upgrade_insecure_url()?;
        check_request_policy(&request, 0)?;
        let body_limit = request.response_body_limit;
        if request.url.is_data() {
            return fetch_data_url(request)
                .map(|response| StreamingFetchResponse::from_buffered(response, body_limit));
        }

        self.fetch_network_stream(request)
    }

    fn fetch_network_stream(
        &self,
        mut request: FetchRequest,
    ) -> Result<StreamingFetchResponse, FetchError> {
        let mut url_list = vec![request.url.clone()];
        for redirect_count in 0..=MAX_REDIRECTS {
            self.admit_hop(&request, redirect_count)?;
            let mut outbound_headers = self.outbound_headers(&request, &url_list)?;
            let cached = self.lookup_cached(&request, &outbound_headers)?;
            if let Some(response) = cached.as_ref() {
                if can_reuse(&request, response) {
                    validate_cors_response(&request, &response.headers)?;
                    return Ok(filtered_cached(request, url_list, response.clone()));
                }
                response.add_validator(&mut outbound_headers);
            }
            let requested_at = Instant::now();
            let transport = self.send_hop(&request, &outbound_headers)?;
            if transport.status == 304
                && let Some(revalidated) = self.revalidate(&request, cached, &transport.headers)?
            {
                return Ok(filtered_cached(request, url_list, revalidated));
            }
            validate_cors_response(&request, &transport.headers)?;

            if let Some(location) = redirect_location(&request, &transport)? {
                if request.redirect == RedirectMode::Manual {
                    return Ok(manual_redirect(request, url_list, transport));
                }
                follow_redirect(&mut request, location, transport.status, redirect_count)?;
                url_list.push(request.url.clone());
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

    fn send_hop(
        &self,
        request: &FetchRequest,
        headers: &HeaderList,
    ) -> Result<TransportStreamResponse, FetchError> {
        if request.cache == RequestCache::OnlyIfCached {
            return Err(FetchError::new(
                FetchErrorKind::Network,
                "only-if-cached request has no reusable HTTP cache entry",
            ));
        }
        let transport = self.send_once_stream(TransportRequest {
            url: &request.url,
            method: &request.method,
            headers,
            body: request.body.as_ref(),
            response_body_limit: request.response_body_limit,
            signal: &request.signal,
            cache: request.cache,
        })?;
        self.store_response_cookies(request, &transport.headers)?;
        Ok(transport)
    }

    /// Checks one request of a redirect chain before anything is sent for it.
    fn admit_hop(&self, request: &FetchRequest, redirect_count: usize) -> Result<(), FetchError> {
        request.signal.check()?;
        check_request_policy(request, redirect_count)?;
        if needs_cors_check(request) && request.mode == RequestMode::SameOrigin {
            return Err(FetchError::new(
                FetchErrorKind::Cors,
                "cross-origin request blocked by same-origin mode",
            ));
        }
        if needs_preflight(request) {
            self.run_preflight(request)?;
        }
        Ok(())
    }

    fn lookup_cached(
        &self,
        request: &FetchRequest,
        headers: &HeaderList,
    ) -> Result<Option<CachedResponse>, FetchError> {
        if !cacheable_request(request, headers) || request.cache == RequestCache::Reload {
            return Ok(None);
        }
        Ok(self
            .response_cache
            .lock()
            .map_err(|_| FetchError::network("response cache lock failed"))?
            .lookup(request, headers))
    }

    /// Refreshes a cached response with the headers of a 304 answer.
    fn revalidate(
        &self,
        request: &FetchRequest,
        cached: Option<CachedResponse>,
        headers: &HeaderList,
    ) -> Result<Option<CachedResponse>, FetchError> {
        let Some(revalidated) = cached
            .filter(CachedResponse::has_validator)
            .and_then(|previous| previous.revalidated(headers))
        else {
            return Ok(None);
        };
        validate_cors_response(request, &revalidated.headers)?;
        self.response_cache
            .lock()
            .map_err(|_| FetchError::network("response cache lock failed"))?
            .insert(revalidated.clone());
        Ok(Some(revalidated))
    }
}

fn can_reuse(request: &FetchRequest, response: &CachedResponse) -> bool {
    match request.cache {
        RequestCache::Default => response.fresh() && !request_forces_validation(request),
        RequestCache::ForceCache | RequestCache::OnlyIfCached => {
            response.fresh() || response.can_serve_stale()
        }
        _ => false,
    }
}

/// Returns where a redirect response leads, unless the request forbids redirects.
fn redirect_location<'a>(
    request: &FetchRequest,
    transport: &'a TransportStreamResponse,
) -> Result<Option<&'a str>, FetchError> {
    if !is_redirect_status(transport.status) {
        return Ok(None);
    }
    let location = transport.headers.get("location");
    if location.is_some() && request.redirect == RedirectMode::Error {
        return Err(FetchError::new(
            FetchErrorKind::Redirect,
            "redirect blocked by request redirect mode",
        ));
    }
    Ok(location)
}

fn follow_redirect(
    request: &mut FetchRequest,
    location: &str,
    status: u16,
    redirect_count: usize,
) -> Result<(), FetchError> {
    if redirect_count == MAX_REDIRECTS {
        return Err(FetchError::new(
            FetchErrorKind::Redirect,
            format!("redirect limit of {MAX_REDIRECTS} was exceeded"),
        ));
    }
    let next_url = request
        .policy
        .upgraded_url(&request.url.resolve(location)?)?;
    if !request.url.origin().is_same_origin(&next_url.origin()) {
        request.headers.remove("authorization");
    }
    rewrite_redirect_method(request, status);
    request.url = next_url;
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::RequestDestination;

    #[test]
    fn a_redirect_to_an_insecure_url_is_upgraded_when_the_page_asks_for_it() {
        for (policy, target) in [
            ("img-src *", "http://b.test/a.png"),
            ("upgrade-insecure-requests", "https://b.test/a.png"),
        ] {
            let page = "https://page.test/";
            let mut request =
                FetchRequest::subresource("https://a.test/a.png", page, RequestDestination::Image)
                    .unwrap();
            let mut container = crate::fetch::csp::PolicyContainer::default();
            container.append_meta(page, policy).unwrap();
            request.policy = std::sync::Arc::new(container);
            follow_redirect(&mut request, "http://b.test/a.png", 302, 0).unwrap();
            assert_eq!(request.url.as_str(), target);
        }
    }
}
