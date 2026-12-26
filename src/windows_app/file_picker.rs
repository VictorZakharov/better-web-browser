//! Browser-owned file selection. Paths stay in this process and never enter renderer IPC.
//!
//! The HTML accept attribute is a picker hint, not validation of selected files.
//! https://html.spec.whatwg.org/multipage/input.html#file-upload-state-(type=file)

mod accept;
mod native;
mod snapshot;

pub(super) use native::NativeFilePicker;

use super::app_state::BrowserState;
use super::platform::{GetForegroundWindow, Hwnd, IsIconic, IsWindowVisible};
use super::tabs::TabId;
use better_web_browser::fetch::{Origin, RequestClient};
use better_web_browser::renderer_process::FilePickerUpdateSink;
use better_web_browser::renderer_protocol::{
    DocumentId, DocumentNodeId, FilePickerRequest, FilePickerUpdate, MAX_FILE_PICKER_CHUNK_BYTES,
};
use std::path::PathBuf;

pub(super) trait FilePickerBackend {
    /// None means the user canceled. The returned paths must never leave the browser.
    fn select(&self, owner: Hwnd, multiple: bool, accept: &str)
    -> Result<Option<Vec<PathBuf>>, ()>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PickerIdentity {
    tab: TabId,
    document: DocumentId,
    session: u64,
    request: u64,
    node: DocumentNodeId,
}

impl PickerIdentity {
    fn for_request(tab: TabId, request: &FilePickerRequest, session: u64) -> Self {
        Self {
            tab,
            document: request.document,
            session,
            request: request.request_id,
            node: request.node,
        }
    }
}

impl BrowserState {
    pub(in crate::windows_app) fn handle_file_picker_request(
        &mut self,
        tab_id: TabId,
        request: FilePickerRequest,
    ) {
        if request.validate().is_err() {
            return;
        }
        let Some((sink, session, origin)) = self.file_picker_route(tab_id, &request) else {
            return;
        };
        let identity = PickerIdentity::for_request(tab_id, &request, session);
        let Some(origin) = origin else {
            send_failed(&sink, &request);
            return;
        };
        if self.file_picker_open.is_some()
            || request.client != RequestClient::default()
            || !self.file_picker_request_is_current(identity, &request, &origin)
            || !self.consume_transient_activation(tab_id, request.document)
        {
            send_failed(&sink, &request);
            return;
        }

        let selection = self.select_files(identity, &request);
        if !self.file_picker_request_is_current(identity, &request, &origin) {
            return;
        }
        if let Some(files) = self.read_selection(selection, &sink, &request)
            && self.file_picker_request_is_current(identity, &request, &origin)
        {
            let _ = send_files(&sink, &request, &files);
        }
    }

    fn file_picker_route(
        &mut self,
        tab_id: TabId,
        request: &FilePickerRequest,
    ) -> Option<(FilePickerUpdateSink, u64, Option<Origin>)> {
        let tab = self.tabs.get_mut(tab_id)?;
        if !tab.navigation.owns_document(request.document) {
            return None;
        }
        let renderer = tab.renderer_session.as_ref()?;
        let origin = tab
            .renderer_fetches
            .resolve_client(request.document, &tab.reader_url, request.client)
            .ok()
            .map(|owner| owner.origin);
        Some((
            renderer.file_picker_update_sink(request.document),
            renderer.snapshot().session_id,
            origin,
        ))
    }

    /// Reads the chosen files, or tells the page why there are none.
    fn read_selection(
        &mut self,
        selection: FileSelection,
        sink: &FilePickerUpdateSink,
        request: &FilePickerRequest,
    ) -> Option<Vec<snapshot::SelectedFile>> {
        match selection {
            FileSelection::Superseded => {}
            FileSelection::Canceled => {
                let _ = sink.try_send(FilePickerUpdate::Canceled {
                    document: request.document,
                    request_id: request.request_id,
                });
            }
            FileSelection::Failed => send_failed(sink, request),
            FileSelection::Chosen(paths) => {
                if let Ok(files) = snapshot::read_selected(&paths, request.multiple) {
                    return Some(files);
                }
                send_failed(sink, request);
                unsafe {
                    self.set_status(
                        "File selection could not be read; choose fewer or smaller files.",
                    );
                }
            }
        }
        None
    }

    /// Runs the native dialog for exactly this request.
    fn select_files(
        &mut self,
        identity: PickerIdentity,
        request: &FilePickerRequest,
    ) -> FileSelection {
        // Show pumps a nested Windows message loop. Pin the exact request before entering it.
        self.file_picker_open = Some(identity);
        let selection =
            self.file_picker_backend
                .select(self.window, request.multiple, &request.accept);
        let still_open = self.file_picker_open == Some(identity);
        self.file_picker_open = None;
        if !still_open {
            return FileSelection::Superseded;
        }
        match selection {
            Ok(Some(paths)) => FileSelection::Chosen(paths),
            Ok(None) => FileSelection::Canceled,
            Err(()) => FileSelection::Failed,
        }
    }

    fn file_picker_request_is_current(
        &mut self,
        identity: PickerIdentity,
        request: &FilePickerRequest,
        origin: &Origin,
    ) -> bool {
        if !may_show_picker(
            self.benchmark.is_some(),
            unsafe { IsWindowVisible(self.window) != 0 },
            unsafe { IsIconic(self.window) != 0 },
            unsafe { GetForegroundWindow() == self.window },
        ) || self.tabs.active_id() != identity.tab
        {
            return false;
        }
        self.tabs.get_mut(identity.tab).is_some_and(|tab| {
            request.request_id == identity.request
                && request.node == identity.node
                && tab.navigation.owns_document(identity.document)
                && tab
                    .renderer_session
                    .as_ref()
                    .is_some_and(|renderer| renderer.snapshot().session_id == identity.session)
                && tab
                    .renderer_fetches
                    .resolve_client(request.document, &tab.reader_url, request.client)
                    .is_ok_and(|client| client.origin == *origin)
        })
    }
}

enum FileSelection {
    Chosen(Vec<PathBuf>),
    Canceled,
    Failed,
    /// Another request replaced this one while the dialog was open.
    Superseded,
}

/// Streams the metadata and contents, stopping at the first refused update.
fn send_files(
    sink: &FilePickerUpdateSink,
    request: &FilePickerRequest,
    files: &[snapshot::SelectedFile],
) -> Result<(), String> {
    sink.try_send(FilePickerUpdate::Start {
        document: request.document,
        request_id: request.request_id,
        files: files.iter().map(|file| file.metadata.clone()).collect(),
    })?;
    for (index, file) in files.iter().enumerate() {
        for (chunk_index, bytes) in file.bytes.chunks(MAX_FILE_PICKER_CHUNK_BYTES).enumerate() {
            sink.try_send(FilePickerUpdate::Chunk {
                document: request.document,
                request_id: request.request_id,
                file_index: index as u8,
                offset: (chunk_index * MAX_FILE_PICKER_CHUNK_BYTES) as u32,
                bytes: bytes.to_vec(),
            })?;
        }
    }
    sink.try_send(FilePickerUpdate::End {
        document: request.document,
        request_id: request.request_id,
    })
}

fn may_show_picker(benchmark: bool, visible: bool, iconic: bool, foreground: bool) -> bool {
    !benchmark && visible && !iconic && foreground
}

fn send_failed(sink: &FilePickerUpdateSink, request: &FilePickerRequest) {
    let _ = sink.try_send(FilePickerUpdate::Failed {
        document: request.document,
        request_id: request.request_id,
    });
}

#[cfg(test)]
mod tests {
    use super::may_show_picker;

    #[test]
    fn hidden_automation_cannot_show_native_dialog() {
        assert!(!may_show_picker(true, true, false, true));
        assert!(!may_show_picker(false, false, false, true));
        assert!(!may_show_picker(false, true, true, true));
        assert!(!may_show_picker(false, true, false, false));
        assert!(may_show_picker(false, true, false, true));
    }
}
