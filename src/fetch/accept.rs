//! The `Accept` value for a request whose author sets none.
//! https://fetch.spec.whatwg.org/#concept-fetch
use super::{FetchRequest, RequestDestination, RequestMode};

impl FetchRequest {
    /// Servers choose a representation by this header, so only a navigation asks for HTML.
    pub fn default_accept(&self) -> &'static str {
        if self.mode == RequestMode::Navigate {
            return "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8";
        }
        match self.destination {
            RequestDestination::Image => "image/avif,image/webp,image/png,image/svg+xml,*/*;q=0.8",
            RequestDestination::Style => "text/css,*/*;q=0.1",
            _ => "*/*",
        }
    }
}
