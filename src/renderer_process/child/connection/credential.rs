//! Document-scoped browser Credential requests and replies.

use super::*;
use crate::renderer_protocol::{CredentialRequest, CredentialUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_credential_request(
        &mut self,
        request: CredentialRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::CredentialRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_credential_update(
        &mut self,
        update: CredentialUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_credential_update(update, connection)
        })
    }
}
