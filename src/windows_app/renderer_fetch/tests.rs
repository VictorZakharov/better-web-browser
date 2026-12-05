use super::*;

pub(super) fn intent(document: DocumentId, url: &str) -> RendererFetchRequest {
    RendererFetchRequest {
        head: better_web_browser::renderer_protocol::FetchRequestHead {
            client: Default::default(),
            resulting_client: Default::default(),
            embedding_client: Default::default(),
            request_id: 7,
            document,
            initiator: FetchInitiator::ScriptApi,
            destination: ResourceDestination::Fetch,
            script_source: None,
            url: url.into(),
            method: "GET".into(),
            headers: Vec::new(),
            mode: FetchMode::Cors,
            credentials: FetchCredentials::SameOrigin,
            cache: FetchCache::Default,
            redirect: FetchRedirect::Follow,
            referrer: FetchReferrer::Client,
            referrer_policy: FetchReferrerPolicy::StrictOriginWhenCrossOrigin,
            body_length: 0,
            keepalive: false,
        },
        body: Vec::new(),
    }
}

#[test]
fn reconstructs_client_referrer_from_the_authoritative_document() {
    let document = DocumentId::new(1).unwrap();
    let request = reconstruct(
        "https://example.test/page",
        intent(document, "https://api.example.test/data"),
    )
    .unwrap();
    assert_eq!(
        request.referrer,
        Referrer::Url(FetchUrl::parse("https://example.test/page").unwrap())
    );
    assert_eq!(request.response_body_limit, MAX_RENDERER_FETCH_STREAM_BYTES);
}

#[test]
fn rejects_renderer_supplied_cross_origin_referrers() {
    let document = DocumentId::new(1).unwrap();
    let mut request = intent(document, "https://example.test/data");
    request.head.referrer = FetchReferrer::Url("https://attacker.test/leak".into());
    let error = reconstruct("https://example.test/page", request).unwrap_err();
    assert_eq!(error.kind(), FetchErrorKind::InvalidRequest);
}

#[test]
fn rejects_script_forbidden_headers_during_reconstruction() {
    let document = DocumentId::new(1).unwrap();
    let mut request = intent(document, "https://example.test/data");
    request
        .head
        .headers
        .push(("cookie".into(), "stolen=1".into()));
    let error = reconstruct("https://example.test/page", request).unwrap_err();
    assert_eq!(error.kind(), FetchErrorKind::InvalidRequest);
}

#[test]
fn execute_rejects_a_stale_document_identity() {
    let active = DocumentId::new(1).unwrap();
    let stale = DocumentId::new(2).unwrap();
    let error = validate_document_identity(active, stale).unwrap_err();
    assert_eq!(error.kind(), FetchErrorKind::InvalidRequest);
}

#[test]
fn worker_script_bytes_are_internal_and_request_modes_are_fixed() {
    let document = DocumentId::new(1).unwrap();
    let mut request = intent(document, "https://cdn.example.test/import.js");
    request.head.initiator = FetchInitiator::ClassicWorker;
    request.head.destination = ResourceDestination::Script;
    request.head.mode = FetchMode::NoCors;
    let accepted = reconstruct("https://example.test/worker.js", request.clone()).unwrap();
    assert_eq!(
        accepted.context,
        better_web_browser::fetch::RequestContext::WorkerScript
    );
    assert_eq!(accepted.destination, RequestDestination::Script);
    request.head.mode = FetchMode::Cors;
    assert_eq!(
        reconstruct("https://example.test/worker.js", request.clone())
            .unwrap_err()
            .kind(),
        FetchErrorKind::InvalidRequest
    );
    request.head.mode = FetchMode::NoCors;
    request.head.destination = ResourceDestination::Fetch;
    assert_eq!(
        reconstruct("https://example.test/worker.js", request)
            .unwrap_err()
            .kind(),
        FetchErrorKind::InvalidRequest
    );
}

#[test]
fn module_worker_entry_cannot_claim_a_cross_origin_response_client() {
    let document = DocumentId::new(1).unwrap();
    let mut request = intent(document, "https://foreign.test/worker.js");
    request.head.initiator = FetchInitiator::ModuleWorker;
    request.head.destination = ResourceDestination::Worker;
    request.head.resulting_client.id = (1_u64 << 63) | 1;
    assert_eq!(
        reconstruct("https://example.test/page", request)
            .unwrap_err()
            .kind(),
        FetchErrorKind::InvalidRequest
    );
}

#[test]
fn media_potential_cors_settings_are_reconstructed_without_opaque_cookie_leakage() {
    let document = DocumentId::new(1).unwrap();
    let mut request = intent(document, "https://media.example.test/clip.mp4");
    request.head.initiator = FetchInitiator::Subresource;
    request.head.destination = ResourceDestination::Video;
    request.head.mode = FetchMode::NoCors;
    request.head.credentials = FetchCredentials::Include;

    let opaque = reconstruct("https://example.test/page", request.clone()).unwrap();
    assert_eq!(opaque.mode, RequestMode::NoCors);
    // The decoder currently receives opaque encoded bytes in the renderer. Keep
    // cross-origin cookies out of that path until it has a separate trusted owner.
    assert_eq!(opaque.credentials, CredentialsMode::SameOrigin);

    request.head.mode = FetchMode::Cors;
    request.head.credentials = FetchCredentials::SameOrigin;
    let anonymous = reconstruct("https://example.test/page", request.clone()).unwrap();
    assert_eq!(anonymous.mode, RequestMode::Cors);
    assert_eq!(anonymous.credentials, CredentialsMode::SameOrigin);

    request.head.credentials = FetchCredentials::Include;
    let credentialed = reconstruct("https://example.test/page", request.clone()).unwrap();
    assert_eq!(credentialed.mode, RequestMode::Cors);
    assert_eq!(credentialed.credentials, CredentialsMode::Include);

    request.head.mode = FetchMode::NoCors;
    request.head.credentials = FetchCredentials::SameOrigin;
    assert_eq!(
        reconstruct("https://example.test/page", request)
            .unwrap_err()
            .kind(),
        FetchErrorKind::InvalidRequest
    );
}

#[test]
fn child_navigation_keeps_its_resulting_client_for_iframe_fetch_metadata() {
    // Without the client, `Sec-Fetch-Dest` said `document`, and MDN's live-example runner
    // served its "this is a demo page" interstitial instead of the embedded example.
    let document = DocumentId::new(1).unwrap();
    let mut request = intent(document, "https://runner.example.test/runner.html");
    request.head.initiator = FetchInitiator::ChildNavigation;
    request.head.destination = ResourceDestination::Document;
    request.head.resulting_client.id = 3;
    let request = reconstruct("https://example.test/page", request).unwrap();
    assert_eq!(request.destination, RequestDestination::Document);
    assert_eq!(request.resulting_client.id, 3);
}
