//! UI-thread admission for renderer Clipboard intents.

use super::*;
use crate::windows_app::{
    app_state::BrowserState,
    platform::{GetForegroundWindow, IsIconic, IsWindowVisible, MessageBoxW},
    tabs::TabId,
    win32_helpers::wide,
};
use better_web_browser::renderer_process::ClipboardUpdateSink;
use better_web_browser::renderer_protocol::{
    ClipboardAction, ClipboardRequest, ClipboardUpdate, ClipboardValue,
};

impl BrowserState {
    /// The current activation ledger is tab/document scoped, not frame scoped.
    /// A descendant cannot borrow a top-level click to access host clipboard.
    fn admits_clipboard_request(
        &mut self,
        tab_id: TabId,
        request: &ClipboardRequest,
        session_id: u64,
        origin: &Origin,
    ) -> bool {
        top_level_clipboard_client_eligible(request.client)
            && clipboard_origin_eligible(origin)
            && self.request_is_current(tab_id, request, session_id, origin)
            && self.consume_transient_activation(tab_id, request.document)
    }

    /// The saved decision, or the person's answer. `None` means that the page changed while the
    /// question was open.
    fn clipboard_permission(
        &mut self,
        tab_id: TabId,
        request: &ClipboardRequest,
        session_id: u64,
        origin: &Origin,
    ) -> Option<bool> {
        let access = match request.action {
            ClipboardAction::ReadText => Access::Read,
            ClipboardAction::WriteText(_) => Access::Write,
        };
        let decision = self.app.clipboard.borrow().decision(origin, access);
        if decision.is_some() {
            return decision;
        }
        let action = match access {
            Access::Read => "read text from",
            Access::Write => "write text to",
        };
        let question = wide(&format!(
            "Allow {} to {action} your system clipboard for this browser session?",
            origin.serialize()
        ));
        let title = wide("Breeze clipboard permission");
        // MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2: denial is the default.
        let accepted =
            unsafe { MessageBoxW(self.window, question.as_ptr(), title.as_ptr(), 0x124) == 6 };
        // MessageBox pumps a nested UI loop. Navigation, tab selection or
        // renderer replacement can happen while the prompt is open.
        if !self.request_is_current(tab_id, request, session_id, origin) {
            return None;
        }
        self.app
            .clipboard
            .borrow_mut()
            .decide(origin.clone(), access, accepted);
        self.broadcast_permission_changes(&origin.serialize());
        Some(accepted)
    }

    fn perform_clipboard_action(
        &self,
        action: &ClipboardAction,
    ) -> Result<ClipboardValue, ClipboardError> {
        match action {
            ClipboardAction::ReadText => self
                .app
                .clipboard
                .borrow()
                .read_text(self.window)
                .map(ClipboardValue::Text),
            ClipboardAction::WriteText(text) => self
                .app
                .clipboard
                .borrow()
                .write_text(self.window, text)
                .map(|()| ClipboardValue::Written),
        }
    }

    pub(in crate::windows_app) fn handle_clipboard_request(
        &mut self,
        tab_id: TabId,
        request: ClipboardRequest,
    ) {
        if request.validate().is_err() {
            return;
        }
        let Some((sink, session_id, owner)) = self.tabs.get_mut(tab_id).and_then(|tab| {
            if !tab.navigation.owns_document(request.document) {
                return None;
            }
            let session = tab.renderer_session.as_ref()?;
            let owner = tab.renderer_fetches.resolve_client(
                request.document,
                &tab.reader_url,
                request.client,
            );
            Some((
                session.clipboard_update_sink(request.document),
                session.snapshot().session_id,
                owner,
            ))
        }) else {
            return;
        };
        let Ok(owner) = owner else {
            reject(&sink, &request, ClipboardError::NotAllowed);
            return;
        };
        if !self.admits_clipboard_request(tab_id, &request, session_id, &owner.origin) {
            reject(&sink, &request, ClipboardError::NotAllowed);
            return;
        }
        let allowed = self.clipboard_permission(tab_id, &request, session_id, &owner.origin);
        if allowed != Some(true)
            || !self.request_is_current(tab_id, &request, session_id, &owner.origin)
        {
            reject(&sink, &request, ClipboardError::NotAllowed);
            return;
        }
        let result = self.perform_clipboard_action(&request.action);
        let _ = sink.try_send(ClipboardUpdate {
            document: request.document,
            request_id: request.request_id,
            result,
        });
    }

    fn request_is_current(
        &mut self,
        tab_id: TabId,
        request: &ClipboardRequest,
        session_id: u64,
        origin: &Origin,
    ) -> bool {
        if self.benchmark.is_some()
            || self.tabs.active_id() != tab_id
            || unsafe {
                IsWindowVisible(self.window) == 0
                    || IsIconic(self.window) != 0
                    || GetForegroundWindow() != self.window
            }
        {
            return false;
        }
        self.tabs.get_mut(tab_id).is_some_and(|tab| {
            tab.navigation.owns_document(request.document)
                && tab
                    .renderer_session
                    .as_ref()
                    .is_some_and(|session| session.snapshot().session_id == session_id)
                && tab
                    .renderer_fetches
                    .resolve_client(request.document, &tab.reader_url, request.client)
                    .is_ok_and(|client| client.origin == *origin)
        })
    }
}

fn reject(sink: &ClipboardUpdateSink, request: &ClipboardRequest, error: ClipboardError) {
    let _ = sink.try_send(ClipboardUpdate {
        document: request.document,
        request_id: request.request_id,
        result: Err(error),
    });
}

fn top_level_clipboard_client_eligible(client: better_web_browser::fetch::RequestClient) -> bool {
    client.id == 0 && !client.opaque
}

fn clipboard_origin_eligible(origin: &Origin) -> bool {
    // Match the SecureContext exposure in the renderer, including loopback HTTP.
    origin.is_potentially_trustworthy()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_is_restricted_to_top_level_client() {
        // The tab-wide activation ledger cannot safely authorize a child frame.
        assert!(top_level_clipboard_client_eligible(
            better_web_browser::fetch::RequestClient {
                id: 0,
                opaque: false
            }
        ));
        assert!(!top_level_clipboard_client_eligible(
            better_web_browser::fetch::RequestClient {
                id: 1,
                opaque: false
            }
        ));
        assert!(!top_level_clipboard_client_eligible(
            better_web_browser::fetch::RequestClient {
                id: 0,
                opaque: true
            }
        ));
    }

    #[test]
    fn origin_admission_matches_secure_context_exposure() {
        for url in [
            "https://example.test/",
            "http://localhost:8080/",
            "http://127.0.0.1:8080/",
            "http://[::1]:8080/",
        ] {
            assert!(
                clipboard_origin_eligible(&Origin::parse(url).unwrap()),
                "{url}"
            );
        }
        assert!(!clipboard_origin_eligible(
            &Origin::parse("http://example.test/").unwrap()
        ));
    }
}
