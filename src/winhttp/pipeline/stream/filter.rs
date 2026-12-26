//! Responses as Fetch exposes them to the requesting context.

use super::super::cache::{CacheCandidate, CachedResponse};
use super::super::needs_cors_check;
use super::{NetworkBodyState, StreamingBody, StreamingFetchResponse};
use crate::fetch::{
    FetchRequest, FetchUrl, HeaderList, RequestContext, RequestMode, ResponseType,
    cors_filtered_headers,
};
use crate::winhttp::client::TransportStreamResponse;

pub(super) fn manual_redirect(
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

pub(super) fn filtered(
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

pub(super) fn filtered_cached(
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
