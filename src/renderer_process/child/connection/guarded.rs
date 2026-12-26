//! Work on the active document, contained so that a failure or panic ends only that document.

use super::super::document::AdvanceResult;
use super::runtime::panic_detail;
use super::*;
use std::panic::{AssertUnwindSafe, catch_unwind};

impl ChildConnection {
    /// Takes the active document for some work, unless it is not `document`.
    pub(super) fn take_document(&mut self, document: DocumentId) -> Option<DocumentRuntime> {
        let runtime = self.document.take()?;
        if runtime.id() != document {
            self.document = Some(runtime);
            return None;
        }
        Some(runtime)
    }

    pub(super) fn keep_document(&mut self, runtime: DocumentRuntime) {
        if !self.stopping {
            self.document = Some(runtime);
        }
    }

    /// Runs `work` and reports its error or panic as the failure of `document`, which then
    /// must not be kept.
    pub(super) fn guard<T>(
        &mut self,
        document: DocumentId,
        work: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        let error = match catch_unwind(AssertUnwindSafe(|| work(self))) {
            Ok(Ok(value)) => return Ok(Some(value)),
            Ok(Err(error)) => error,
            Err(payload) => panic_detail(payload),
        };
        self.send_document_failure(document, error)?;
        Ok(None)
    }

    /// Runs `deliver` on the document if it is still active and publishes its update.
    pub(super) fn deliver_to_document(
        &mut self,
        document: DocumentId,
        deliver: impl FnOnce(&mut DocumentRuntime, &mut Self) -> Result<Option<AdvanceResult>, String>,
    ) -> Result<(), String> {
        match self.take_document(document) {
            Some(runtime) => self.deliver_to(runtime, deliver),
            None => Ok(()),
        }
    }

    pub(super) fn deliver_to(
        &mut self,
        mut runtime: DocumentRuntime,
        deliver: impl FnOnce(&mut DocumentRuntime, &mut Self) -> Result<Option<AdvanceResult>, String>,
    ) -> Result<(), String> {
        let delivered = self.guard(runtime.id(), |connection| deliver(&mut runtime, connection))?;
        let Some(update) = delivered else {
            return Ok(());
        };
        if let Some(update) = update {
            self.send_document_update(update)?;
        }
        self.keep_document(runtime);
        Ok(())
    }

    pub(super) fn send_message(&self, message: &RendererMessage) -> Result<(), String> {
        self.writer
            .send_renderer(message)
            .map_err(|error| error.to_string())
    }
}
