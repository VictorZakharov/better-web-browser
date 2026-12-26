//! What pages and workers send the browser about shared and service workers.
//!
//! A page's messages arrive on a channel it opened, a worker's from its thread in a hidden
//! process. Script content inside them, such as a serialized message, passes through unread.

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(super) enum FromPage {
    SharedConnect {
        url: String,
        name: String,
        module: bool,
        credentials: String,
    },
    /// The page's `navigator.serviceWorker`, which hears about every registration of its origin.
    Attach,
    /// A message for a port in a worker, or its close without data.
    Port {
        worker: u32,
        endpoint: u32,
        data: Option<String>,
    },
    WorkerMessage {
        worker: u32,
        data: String,
    },
    Register {
        request: u32,
        url: String,
        scope: Option<String>,
        module: bool,
        update_via_cache: String,
    },
    GetRegistration {
        request: u32,
        url: String,
    },
    GetRegistrations {
        request: u32,
    },
    Ready {
        request: u32,
    },
    Update {
        request: u32,
        registration: u32,
    },
    Unregister {
        request: u32,
        registration: u32,
    },
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(super) enum FromWorker {
    /// Network or storage work waits in the hidden process.
    Wake,
    Started,
    Ended {
        error: Option<String>,
    },
    HandlesFetch,
    Port {
        client: String,
        endpoint: u32,
        data: Option<String>,
    },
    ClientMessage {
        client: String,
        data: String,
    },
    /// An event's promises have settled.
    Done {
        event: u32,
        ok: bool,
    },
    Respond {
        event: u32,
        #[serde(flatten)]
        head: ResponseHead,
    },
    Chunk {
        event: u32,
        data: String,
    },
    End {
        event: u32,
    },
    /// The worker left the request to the network.
    Fallback {
        event: u32,
    },
    FetchError {
        event: u32,
        message: String,
    },
    SkipWaiting {
        request: u32,
    },
    Claim {
        request: u32,
    },
    GetClient {
        request: u32,
        client: String,
    },
    MatchAll {
        request: u32,
        kind: String,
        uncontrolled: bool,
    },
    Update {
        request: u32,
        registration: u32,
    },
    Unregister {
        request: u32,
        registration: u32,
    },
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ResponseHead {
    pub(super) status: u16,
    pub(super) headers: Vec<(String, String)>,
    pub(super) url: String,
    pub(super) response_type: String,
    pub(super) redirected: bool,
    /// Names a response whose content the browser kept from the worker.
    pub(super) opaque: Option<String>,
}
