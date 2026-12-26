use super::*;
use crate::renderer_protocol::{
    Attachment, Base64Bytes, CredentialAction, CredentialError, CredentialUpdate, CredentialValue,
    DocumentId, Requirement,
};

struct Page {
    runtime: ScriptRuntime,
    body: dom::NodeRef,
    actions: Vec<crate::engine::ScriptCredentialAction>,
}

/// Runs `script`, in which `show(name, promise)` writes how a promise settles to the body.
fn page(url: &str, script: &str) -> Page {
    let dom = dom::parse_with_scripting(
        &format!(
            r#"<body><script>
            const show = (name, promise) => promise.then(
                value => document.body.setAttribute(name, JSON.stringify(value)),
                error => document.body.setAttribute(name, error.name));
            {script}</script></body>"#
        ),
        true,
    );
    let mut runtime = ScriptRuntime::new(dom.document.clone(), url);
    let initial = runtime.execute_initial(&script_inputs(&dom));
    assert!(initial.errors.is_empty(), "{:?}", initial.errors);
    Page {
        runtime,
        body: dom.elements_named("body").next().unwrap(),
        actions: initial.credential_actions,
    }
}

impl Page {
    fn reply(&mut self, index: usize, result: Result<CredentialValue, CredentialError>) {
        let outcome = self.runtime.deliver_credential_update(CredentialUpdate {
            document: DocumentId::new(1).unwrap(),
            request_id: self.actions[index].request_id,
            result,
        });
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    }

    fn shown(&self, name: &str) -> Option<String> {
        self.body.attr(name)
    }
}

#[test]
fn creating_a_passkey_sends_its_options_and_returns_the_credential() {
    let mut page = page(
        "https://login.example.com/",
        r#"
        document.body.setAttribute('data-hook', typeof __receiveCredentialUpdate);
        navigator.credentials.create({publicKey: {
            challenge: new Uint8Array([9, 0, 255, 9]).subarray(1, 3),
            rp: {id: 'example.com', name: 'Example'},
            user: {id: new Uint8Array([1, 2]).buffer, name: 'sam', displayName: 'Sam'},
            pubKeyCredParams: [{type: 'public-key', alg: -7}, {type: 'other', alg: 1}],
            excludeCredentials: [{type: 'public-key', id: new Uint8Array([5]), transports: ['usb']}],
            authenticatorSelection: {residentKey: 'required', userVerification: 'a new value'},
            extensions: {credProps: true}
        }}).then(credential => {
            const {response} = credential;
            document.body.setAttribute('data-types', [
                credential instanceof PublicKeyCredential, credential instanceof Credential,
                response instanceof AuthenticatorAttestationResponse,
                credential.rawId === credential.rawId, credential.rawId.byteLength,
                response.getTransports(), response.getPublicKeyAlgorithm(),
                response.getPublicKey(), credential.getClientExtensionResults().credProps.rk,
                new TextDecoder().decode(response.clientDataJSON)].join());
            show('data-json', Promise.resolve(credential));
        });"#,
    );
    assert_eq!(page.shown("data-hook").as_deref(), Some("undefined"));
    let CredentialAction::Create(options) = &page.actions[0].action else {
        panic!("{:?}", page.actions);
    };
    assert_eq!(options.challenge.0, [0, 255]);
    assert_eq!(options.rp_id.as_deref(), Some("example.com"));
    assert_eq!(options.user_id.0, [1, 2]);
    assert_eq!(options.algorithms, [-7]);
    assert_eq!(options.exclude[0].id.0, [5]);
    assert_eq!(options.exclude[0].transports, ["usb"]);
    assert_eq!(options.resident_key, Requirement::Required);
    assert_eq!(options.user_verification, Requirement::Preferred);
    page.reply(
        0,
        Ok(CredentialValue::Created {
            id: Base64Bytes(vec![0xfb, 0xff]),
            client_data: Base64Bytes(b"{}".to_vec()),
            attestation_object: Base64Bytes(vec![1]),
            authenticator_data: Base64Bytes(vec![0; 37]),
            transports: vec!["internal".into()],
            attachment: Some(Attachment::Platform),
            discoverable: Some(true),
        }),
    );
    assert_eq!(
        page.shown("data-types").as_deref(),
        Some("true,true,true,true,2,internal,0,,true,{}")
    );
    let json: serde_json::Value = serde_json::from_str(&page.shown("data-json").unwrap()).unwrap();
    assert_eq!(json["id"], "-_8");
    assert_eq!(json["authenticatorAttachment"], "platform");
    assert_eq!(json["response"]["clientDataJSON"], "e30");
    assert_eq!(json["response"]["transports"][0], "internal");
    assert_eq!(json["clientExtensionResults"]["credProps"]["rk"], true);
}

#[test]
fn signing_in_can_succeed_fail_or_be_aborted() {
    let mut page = page(
        "https://example.com/",
        r#"
        const publicKey = PublicKeyCredential.parseRequestOptionsFromJSON({
            challenge: 'AP8', allowCredentials: [{type: 'public-key', id: 'BQ'}]});
        show('data-signed', navigator.credentials.get({publicKey}));
        show('data-refused', navigator.credentials.get({publicKey}));
        const controller = new AbortController();
        show('data-aborted', navigator.credentials.get({publicKey, signal: controller.signal}));
        // Requests start in a task of their own, so the abort follows them.
        Promise.resolve().then(() => controller.abort());
        show('data-already', navigator.credentials.get({publicKey, signal: AbortSignal.abort()}));"#,
    );
    let CredentialAction::Get(options) = &page.actions[0].action else {
        panic!("{:?}", page.actions);
    };
    assert_eq!(options.challenge.0, [0, 255]);
    assert_eq!(options.rp_id, None);
    assert_eq!(options.allow[0].id.0, [5]);
    // The aborted request is withdrawn; the one that was aborted beforehand is never sent.
    assert_eq!(page.actions.len(), 4);
    assert_eq!(
        page.actions[3].action,
        CredentialAction::Cancel {
            target: page.actions[2].request_id
        }
    );
    page.reply(
        0,
        Ok(CredentialValue::Asserted {
            id: Base64Bytes(vec![5]),
            client_data: Base64Bytes(b"{}".to_vec()),
            authenticator_data: Base64Bytes(vec![0; 37]),
            signature: Base64Bytes(vec![7]),
            user_handle: Some(Base64Bytes(vec![1, 2])),
            attachment: None,
        }),
    );
    page.reply(1, Err(CredentialError::NotAllowed));
    page.reply(2, Err(CredentialError::NotAllowed));
    let signed: serde_json::Value =
        serde_json::from_str(&page.shown("data-signed").unwrap()).unwrap();
    assert_eq!(signed["response"]["signature"], "Bw");
    assert_eq!(signed["response"]["userHandle"], "AQI");
    assert_eq!(signed.get("authenticatorAttachment"), None);
    assert_eq!(
        page.shown("data-refused").as_deref(),
        Some("NotAllowedError")
    );
    assert_eq!(page.shown("data-aborted").as_deref(), Some("AbortError"));
    assert_eq!(page.shown("data-already").as_deref(), Some("AbortError"));
}

#[test]
fn invalid_and_unsupported_requests_never_reach_the_browser() {
    let mut page = page(
        "https://example.com/",
        r#"
        const {credentials} = navigator, challenge = new Uint8Array(1);
        const rp = {name: 'x'}, pubKeyCredParams = [], user = {id: challenge, name: 'x', displayName: 'x'};
        show('data-empty', credentials.get({}));
        show('data-missing', credentials.get({publicKey: {}}));
        show('data-text', credentials.get({publicKey: {challenge: 'text'}}));
        show('data-conditional', credentials.get({publicKey: {challenge}, mediation: 'conditional'}));
        show('data-silent', credentials.get({publicKey: {challenge}, mediation: 'silent'}));
        show('data-user', credentials.create({publicKey: {challenge, rp, pubKeyCredParams,
            user: {...user, id: new Uint8Array(65)}}}));
        show('data-algorithm', credentials.create({publicKey: {challenge, rp, user,
            pubKeyCredParams: [{type: 'other', alg: 1}]}}));
        show('data-autofill', PublicKeyCredential.isConditionalMediationAvailable());
        show('data-available', PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable());
        document.body.setAttribute('data-shape', [credentials === navigator.credentials,
            credentials instanceof CredentialsContainer, 'credentials' in navigator].join());"#,
    );
    for (name, expected) in [
        ("data-empty", "NotSupportedError"),
        ("data-missing", "TypeError"),
        ("data-text", "TypeError"),
        ("data-conditional", "TypeError"),
        ("data-silent", "null"),
        ("data-user", "TypeError"),
        ("data-algorithm", "NotSupportedError"),
        ("data-autofill", "false"),
        ("data-shape", "true,true,true"),
    ] {
        assert_eq!(page.shown(name).as_deref(), Some(expected), "{name}");
    }
    assert_eq!(page.actions.len(), 1);
    assert_eq!(
        page.actions[0].action,
        CredentialAction::PlatformVerifierAvailable
    );
    page.reply(0, Ok(CredentialValue::PlatformVerifier { available: true }));
    assert_eq!(page.shown("data-available").as_deref(), Some("true"));
}

#[test]
fn an_insecure_page_has_no_credentials() {
    let page = page(
        "http://example.com/",
        "show('data-shape', Promise.resolve(['credentials' in navigator, typeof PublicKeyCredential]));",
    );
    assert_eq!(
        page.shown("data-shape").as_deref(),
        Some(r#"[false,"undefined"]"#)
    );
}

#[test]
fn an_embedded_document_is_refused_and_its_other_objects_stay_untouched() {
    let page = page(
        "https://example.com/",
        r#"const frame = document.body.appendChild(document.createElement('iframe'));
        const inner = frame.contentWindow;
        show('data-shape', Promise.resolve(inner.eval("['credentials' in navigator, 'credentials' in {}]")));
        show('data-get', inner.eval(
            "navigator.credentials.get({publicKey: {challenge: new Uint8Array(1)}})"));"#,
    );
    assert_eq!(page.shown("data-shape").as_deref(), Some("[true,false]"));
    assert_eq!(page.shown("data-get").as_deref(), Some("NotAllowedError"));
    assert!(page.actions.is_empty());
}

#[test]
fn a_foreign_object_has_its_own_interface() {
    let page = page(
        "https://example.com/",
        "const element = document.createElementNS('http://www.w3.org/2000/svg', 'foreignObject');
        show('data-shape', Promise.resolve(element instanceof SVGForeignObjectElement));",
    );
    assert_eq!(page.shown("data-shape").as_deref(), Some("true"));
}
