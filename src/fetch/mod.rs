//! Standards-facing request and response model shared by browser networking consumers.
//!
//! The model follows the WHATWG Fetch and URL concepts. Platform transports remain responsible
//! for DNS, proxying, HTTP framing, TLS, and certificate verification.

mod accept;
mod body;
mod cancellation;
mod client;
mod cors;
pub mod csp;
mod domain;
mod error;
mod headers;
pub mod integrity;
mod request;
mod response;
mod url;

pub use body::Body;
pub use cancellation::{FetchController, FetchSignal};
pub use client::RequestClient;
pub use error::{FetchError, FetchErrorKind};
pub use headers::{Header, HeaderList, is_cors_safelisted_request_header};
pub use request::{
    CredentialsMode, FetchRequest, RedirectMode, Referrer, ReferrerPolicy, RequestCache,
    RequestContext, RequestDestination, RequestMode,
};
pub use response::{FetchResponse, ResponseType, is_javascript_type};
pub use url::{FetchUrl, Origin};

pub use domain::is_registrable_suffix_or_equal;

pub(crate) use cors::{
    cors_filtered_headers, needs_cors_check, needs_preflight, validate_cors_response,
    validate_preflight_response,
};
