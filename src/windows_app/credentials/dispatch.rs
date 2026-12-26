//! UI-thread admission for Web Authentication requests.

use super::*;
use crate::windows_app::{
    app_state::BrowserState,
    platform::{GetForegroundWindow, IsIconic, IsWindowVisible},
};
use better_web_browser::fetch::RequestClient;
use better_web_browser::renderer_process::CredentialUpdateSink;
use better_web_browser::renderer_protocol::{
    CredentialAction, CredentialRequest, CredentialUpdate, CredentialValue,
};

type Work = Box<dyn FnOnce(&native::Cancellation) -> native::Outcome + Send>;

fn is_top_level(client: RequestClient) -> bool {
    client.id == 0 && !client.opaque
}

impl BrowserState {
    /// Checks a request that shows the system prompt, and returns what the worker thread does.
    fn prompt_work(
        &mut self,
        tab_id: TabId,
        document: DocumentId,
        origin: Option<Origin>,
        action: CredentialAction,
    ) -> Result<Work, CredentialError> {
        let origin = origin.ok_or(CredentialError::NotAllowed)?;
        let requested = match &action {
            CredentialAction::Create(options) => options.rp_id.as_deref(),
            CredentialAction::Get(options) => options.rp_id.as_deref(),
            _ => None,
        };
        let party = relying_party(&origin, requested)?;
        if !self.may_prompt_for_credential(tab_id, document) {
            return Err(CredentialError::NotAllowed);
        }
        let window = self.window as usize;
        Ok(Box::new(move |cancellation| match action {
            CredentialAction::Create(options) => {
                let data = client_data("webauthn.create", &options.challenge, &origin);
                native::create(window, &party, &options, data, cancellation)
            }
            CredentialAction::Get(options) => {
                let data = client_data("webauthn.get", &options.challenge, &origin);
                native::get(window, &party, &options, data, cancellation)
            }
            _ => Err(CredentialError::Unknown),
        }))
    }

    pub(in crate::windows_app) fn handle_credential_request(
        &mut self,
        tab_id: TabId,
        request: CredentialRequest,
    ) {
        if request.validate().is_err() {
            return;
        }
        let Some((sink, owner)) = self.tabs.get_mut(tab_id).and_then(|tab| {
            if !tab.navigation.owns_document(request.document) {
                return None;
            }
            let session = tab.renderer_session.as_ref()?;
            let owner = tab.renderer_fetches.resolve_client(
                request.document,
                &tab.reader_url,
                request.client,
            );
            Some((session.credential_update_sink(request.document), owner))
        }) else {
            return;
        };
        let reply = Reply {
            sink,
            document: request.document,
            request_id: request.request_id,
        };
        let key = |id| (tab_id, request.document, id);
        let work: Work = match request.action {
            CredentialAction::Cancel { target } => {
                let wanted = key(target);
                self.app
                    .credentials
                    .borrow()
                    .cancel(|active| *active == wanted);
                return;
            }
            CredentialAction::PlatformVerifierAvailable => Box::new(|_| {
                Ok(CredentialValue::PlatformVerifier {
                    available: native::platform_verifier_available(),
                })
            }),
            // Permissions Policy cannot delegate this to a frame yet, so frames are refused.
            action => {
                let origin = owner
                    .ok()
                    .filter(|owner| {
                        is_top_level(request.client) && owner.origin.is_potentially_trustworthy()
                    })
                    .map(|owner| owner.origin);
                match self.prompt_work(tab_id, request.document, origin, action) {
                    Ok(work) => work,
                    Err(error) => return reply.send(Err(error)),
                }
            }
        };
        self.app
            .credentials
            .borrow_mut()
            .start(key(reply.request_id), reply, work);
    }

    /// Windows shows its prompt over this window, so the page has to be the one in front.
    fn may_prompt_for_credential(&mut self, tab_id: TabId, document: DocumentId) -> bool {
        let in_front = self.benchmark.is_none()
            && self.tabs.active_id() == tab_id
            && unsafe {
                IsWindowVisible(self.window) != 0
                    && IsIconic(self.window) == 0
                    && GetForegroundWindow() == self.window
            };
        if !in_front {
            return false;
        }
        let activated = self.consume_transient_activation(tab_id, document);
        let first = self
            .app
            .credentials
            .borrow_mut()
            .prompted
            .insert((tab_id, document));
        activated || first
    }

    pub(in crate::windows_app) fn retire_credentials_for_tab(&self, tab_id: TabId) {
        self.app.credentials.borrow_mut().retire_tab(tab_id);
    }

    pub(in crate::windows_app) fn retire_credentials_for_window(&self) {
        for tab in self.tabs.iter() {
            self.retire_credentials_for_tab(tab.id);
        }
    }
}

#[derive(Clone)]
struct Reply {
    sink: CredentialUpdateSink,
    document: DocumentId,
    request_id: u64,
}

impl Reply {
    fn send(&self, result: native::Outcome) {
        // A document that has gone away no longer waits for its answer.
        let _ = self.sink.try_send(CredentialUpdate {
            document: self.document,
            request_id: self.request_id,
            result,
        });
    }
}

impl CredentialService {
    /// Windows answers when its prompt closes, which can take minutes, so each request waits on a
    /// thread of its own.
    fn start(
        &mut self,
        key: RequestKey,
        reply: Reply,
        work: Box<dyn FnOnce(&native::Cancellation) -> native::Outcome + Send>,
    ) {
        const MAX_ACTIVE_REQUESTS: usize = 8;
        let cancellation = native::Cancellation::new();
        {
            let mut active = self.active();
            if active.len() >= MAX_ACTIVE_REQUESTS || active.contains_key(&key) {
                return reply.send(Err(CredentialError::NotAllowed));
            }
            active.insert(key, cancellation.clone());
        }
        let requests = Arc::clone(&self.active);
        let unstarted = reply.clone();
        let spawned = std::thread::Builder::new()
            .name("breeze-credential".into())
            .spawn(move || {
                let result = work(&cancellation);
                requests
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .remove(&key);
                reply.send(result);
            });
        if spawned.is_err() {
            self.active().remove(&key);
            unstarted.send(Err(CredentialError::Unknown));
        }
    }
}
