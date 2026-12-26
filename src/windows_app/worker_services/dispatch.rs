//! Passes a page's worker messages to the services, with the page's identity.

use super::super::{BrowserState, tabs::TabId};
use better_web_browser::renderer_protocol::WorkerServiceRequest;

impl BrowserState {
    pub(in crate::windows_app) fn handle_worker_service_request(
        &mut self,
        id: TabId,
        request: WorkerServiceRequest,
    ) {
        let Some(tab) = self
            .tabs
            .get_mut(id)
            .filter(|tab| tab.navigation.owns_document(request.document))
        else {
            return;
        };
        let owner =
            tab.renderer_fetches
                .resolve_client(request.document, &tab.reader_url, request.client);
        let (Ok(owner), Some(session)) = (owner, tab.renderer_session.as_ref()) else {
            return;
        };
        let sink = session.worker_service_sink(request.document);
        self.app.worker_services.page_message(
            (id, request.document, request.client.id),
            owner,
            request.source,
            sink,
            &request.payload,
        );
    }
}
