//! Renderer endpoint state machine over the two inherited anonymous pipes.

mod broadcast_channel;
mod clipboard;
mod credential;
mod database;
mod device;
mod fetch;
mod file_picker;
mod geolocation;
mod guarded;
mod inbox;
mod interaction;
mod media;
mod media_capture;
mod media_devices;
mod mutations;
mod navigation;
mod notification;
mod peer_sockets;
mod permission;
mod policy;
mod protocol_handler;
mod runtime;
mod sensor;
mod speech;
mod stage_reports;
mod state;
mod task_diagnostics;
mod wake_lock;
mod websocket;
mod worker_service;
mod writer;

pub(in crate::renderer_process::child) use self::fetch::PendingFetchBatch;
use self::fetch::state::FetchState;
pub(in crate::renderer_process::child) use self::fetch::state::ScriptFetchDelivery;
pub(in crate::renderer_process::child) use self::inbox::AnswerSignal;
use self::inbox::{Inbox, Work};
pub(in crate::renderer_process::child) use self::media::MediaOperationCompletion;
use self::state::{IncomingDocumentState, IncomingStorageUpdate};
pub(in crate::renderer_process::child) use self::writer::SharedWriter;
use super::document::{DocumentRuntime, RendererTextSystem};
use super::handle_test;
use crate::limits::MAX_RENDERER_PRESENTATION_BYTES;
use crate::renderer_protocol::{
    BrowserMessage, DocumentId, DocumentStart, FrameReader, FrameWriter, ProtocolError,
    RENDERER_DIAGNOSTIC_INTERNAL_ERROR, RENDERER_DIAGNOSTIC_PARSER_YIELDED,
    RENDERER_DIAGNOSTIC_PROTOCOL_ERROR, RENDERER_DIAGNOSTIC_TASK_STAGE,
    RENDERER_DIAGNOSTIC_TASK_STARTED, RendererDiagnostic, RendererMessage, RendererPresentation,
    TestCommand, TransferAssembler, TransferChunk,
};
use std::collections::VecDeque;
use std::fs::File;
use std::time::{Duration, Instant};

const PROCESSED_WORK_ACK_INTERVAL: Duration = Duration::from_millis(250);

pub(super) struct ChildConnection {
    inbox: Inbox,
    writer: writer::SharedWriter,
    stages: stage_reports::StageReports,
    test_mode: bool,
    /// How long the parser works before the page may paint.
    parser_slice: Duration,
    stopping: bool,
    /// See `BrowserMessage::AccessibilityPolicy`; new documents start with it.
    accessibility_enabled: bool,
    pending: VecDeque<BrowserMessage>,
    pending_fetch_deliveries: VecDeque<ScriptFetchDelivery>,
    fetches: FetchState,
    incoming_document: Option<IncomingDocument>,
    streaming_document: Option<(DocumentId, usize)>,
    incoming_storage_update: Option<IncomingStorageUpdate>,
    document: Option<DocumentRuntime>,
    // Browser-authoritative corrections can already be in the pipe when DocumentFailed retires
    // the runtime. Keep its identity long enough to validate and drain those transfers.
    failed_document: Option<DocumentId>,
    prepared_text: Option<RendererTextSystem>,
    media: Option<media::AsyncMediaClient>,
    next_request_id: u64,
    next_batch_id: u64,
    last_processed_work_ack: Instant,
    /// The display items of the last presentation sent, which the broker also keeps; the next
    /// presentation of that document sends its items as edits to them.
    presented_items: Option<(DocumentId, u64, Vec<crate::engine::DisplayItem>)>,
}

impl ChildConnection {
    pub(super) fn parser_slice(&self) -> Duration {
        self.parser_slice
    }

    /// Lets tests tell an early frame from one that the document had to wait at.
    pub(super) fn report_parser_yield(&mut self) {
        self.send_diagnostic(RENDERER_DIAGNOSTIC_PARSER_YIELDED, "");
    }

    pub(super) fn reports_parser_yields(&self) -> bool {
        self.test_mode
    }

    pub(super) fn new(
        mut reader: FrameReader<File>,
        writer: FrameWriter<File>,
        test_mode: bool,
        text: RendererTextSystem,
        media: Option<crate::media_process::MediaClient>,
        parser_slice: Duration,
    ) -> Result<Self, String> {
        let writer = writer::SharedWriter::new(writer);
        let inbox = Inbox::new(move || reader.read_browser())?;
        let media = media
            .map(|client| media::AsyncMediaClient::new(client, writer.clone(), inbox.signal()));
        let stage_writer = writer.clone();
        let stages = stage_reports::StageReports::new(move |stage| {
            // A closed pipe ends the renderer at its next message; the step is only a hint.
            if let Ok(diagnostic) = RendererDiagnostic::new(RENDERER_DIAGNOSTIC_TASK_STAGE, stage) {
                let _ = stage_writer.send_renderer(&RendererMessage::Diagnostic(diagnostic));
            }
        });
        Ok(Self {
            inbox,
            writer,
            stages,
            test_mode,
            parser_slice,
            stopping: false,
            accessibility_enabled: false,
            pending: VecDeque::new(),
            pending_fetch_deliveries: VecDeque::new(),
            fetches: FetchState::default(),
            incoming_document: None,
            streaming_document: None,
            incoming_storage_update: None,
            document: None,
            failed_document: None,
            // Ready is sent only after this renderer-owned dependency is initialized. Otherwise
            // the browser can submit a document to a process that is not actually command-ready.
            prepared_text: Some(text),
            media,
            next_request_id: 1,
            next_batch_id: 1,
            last_processed_work_ack: Instant::now(),
            presented_items: None,
        })
    }

    pub(super) fn run(mut self) -> Result<(), String> {
        while !self.stopping {
            if let Some(delivery) = self.pending_fetch_deliveries.pop_front() {
                self.deliver_script_fetch(delivery)?;
                self.acknowledge_processed_work()?;
                continue;
            }
            let Some(message) = self.next_message()? else {
                self.run_answered_tasks()?;
                self.acknowledge_processed_work()?;
                continue;
            };
            let acknowledge = !matches!(
                message,
                BrowserMessage::Ping(_)
                    | BrowserMessage::Shutdown
                    | BrowserMessage::ProtocolFailure(_)
            );
            self.report_task(&message)?;
            let handled = self.handle(message);
            self.stages.finish();
            if let Err(error) = handled {
                self.send_diagnostic(RENDERER_DIAGNOSTIC_INTERNAL_ERROR, &error);
                return Err(error);
            }
            if acknowledge {
                self.acknowledge_processed_work()?;
            }
        }
        Ok(())
    }

    /// `None` when an answer to the page's own work arrived first.
    fn next_message(&mut self) -> Result<Option<BrowserMessage>, String> {
        if let Some(message) = self.pending.pop_front() {
            return Ok(Some(message));
        }
        match self.inbox.next() {
            Ok(Work::Message(message)) => Ok(Some(*message)),
            Ok(Work::Answer) => Ok(None),
            Err(error) => {
                self.send_protocol_diagnostic(&error);
                Err(error.to_string())
            }
        }
    }

    fn report_task(&mut self, message: &BrowserMessage) -> Result<(), String> {
        if let Some(task) = self.renderer_task_label(message) {
            let diagnostic = RendererDiagnostic::new(RENDERER_DIAGNOSTIC_TASK_STARTED, task)
                .map_err(|error| error.to_string())?;
            self.send_message(&RendererMessage::Diagnostic(diagnostic))?;
        }
        Ok(())
    }

    fn acknowledge_processed_work(&mut self) -> Result<(), String> {
        media::acknowledge_renderer_progress(&mut self.writer, &mut self.last_processed_work_ack)
    }

    pub(super) fn shared_writer(&self) -> SharedWriter {
        self.writer.clone()
    }

    pub(super) fn allocate_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id = id.checked_add(1).unwrap_or(1);
        id
    }

    fn handle(&mut self, message: BrowserMessage) -> Result<(), String> {
        match message {
            BrowserMessage::GpuCanvasPolicy { document, enabled } => {
                self.gpu_canvas_policy(document, enabled)
            }
            BrowserMessage::AccessibilityPolicy { enabled } => self.accessibility_policy(enabled),
            BrowserMessage::Ping(token) => self.send_message(&RendererMessage::Pong(token)),
            BrowserMessage::Shutdown => self.shutdown(),
            BrowserMessage::ProtocolFailure(_) => Err("browser rejected renderer IPC".into()),
            BrowserMessage::Test(command) => self.run_test_command(command),
            BrowserMessage::BeginDocument(start) => self.begin_document(start),
            BrowserMessage::BeginStreamingDocument(start) => self.begin_streaming_document(start),
            BrowserMessage::AbortDocument { document, message } => {
                self.abort_navigation(document, message)
            }
            BrowserMessage::DocumentChunk(chunk) => self.document_chunk(chunk),
            BrowserMessage::EndDocument(document) => self.finish_document(document),
            BrowserMessage::CookieSnapshot(snapshot) => self.document_state_cookie(snapshot),
            BrowserMessage::StorageSnapshotStart(start) => self.document_state_start(start),
            BrowserMessage::StorageSnapshotEntry(entry) => self.document_state_entry(entry),
            BrowserMessage::StorageSnapshotEnd(end) => self.document_state_end(end),
            BrowserMessage::StorageSync(sync) => self.synchronize_storage(sync),
            BrowserMessage::WebSocketEvent(event) => self.deliver_websocket_event(event),
            BrowserMessage::DatabaseEvent(event) => self.deliver_database_event(event),
            BrowserMessage::SpeechUpdate(update) => self.deliver_speech_update(update),
            BrowserMessage::NotificationUpdate(update) => self.deliver_notification_update(update),
            BrowserMessage::PermissionUpdate(update) => self.deliver_permission_update(update),
            BrowserMessage::GeolocationUpdate(update) => self.deliver_geolocation_update(update),
            BrowserMessage::MediaDeviceUpdate(update) => self.deliver_media_device_update(update),
            BrowserMessage::MediaCaptureUpdate(update) => self.deliver_media_capture_update(update),
            BrowserMessage::MediaCaptureFrame(frame) => self.deliver_media_capture_frame(frame),
            BrowserMessage::SensorUpdate(update) => self.deliver_sensor_update(update),
            BrowserMessage::ClipboardUpdate(update) => self.deliver_clipboard_update(update),
            BrowserMessage::CredentialUpdate(update) => self.deliver_credential_update(update),
            BrowserMessage::DeviceUpdate(update) => self.deliver_device_update(update),
            BrowserMessage::WorkerServiceUpdate(update) => self.deliver_worker_service(update),
            BrowserMessage::PeerSocketUpdate(update) => self.deliver_peer_socket_update(update),
            BrowserMessage::FilePickerUpdate(update) => self.deliver_file_picker_update(update),
            BrowserMessage::BroadcastDelivery(delivery) => self.deliver_broadcast(delivery),
            BrowserMessage::AdvanceTime {
                document,
                elapsed_micros,
                max_callbacks,
            } => self.advance_document(document, elapsed_micros, max_callbacks),
            BrowserMessage::ViewportChanged { document, viewport } => {
                self.resize_document(document, viewport)
            }
            BrowserMessage::Input(input) => self.interact_document(input),
            BrowserMessage::PresentationAcknowledged(acknowledgement) => {
                self.acknowledge_presentation(acknowledgement)
            }
            BrowserMessage::FullscreenResponse(response) => self.fullscreen_response(response),
            BrowserMessage::PointerLockResponse(response) => self.pointer_lock_response(response),
            BrowserMessage::WakeLockUpdate(update) => self.deliver_wake_lock_update(update),
            BrowserMessage::CancelDocument(document) => self.cancel_navigation(document),
            message @ (BrowserMessage::FetchResponseStart(_)
            | BrowserMessage::FetchResponseChunk(_)
            | BrowserMessage::FetchResponseEnd(_)
            | BrowserMessage::FetchResponseAbort(_)) => self.fetch_response(message),
            BrowserMessage::Hello { .. } => Err("duplicate renderer Hello".into()),
        }
    }

    fn run_test_command(&mut self, command: TestCommand) -> Result<(), String> {
        if !self.test_mode {
            return Err("test command rejected".into());
        }
        if command == TestCommand::DocumentError {
            let document = self
                .document
                .as_ref()
                .map(DocumentRuntime::id)
                .ok_or_else(|| {
                    "document error injection requires an active document".to_string()
                })?;
            return self.send_document_failure(document, "injected document error".into());
        }
        handle_test(
            command,
            &mut *self.writer.lock().map_err(|error| error.to_string())?,
        )
    }

    fn fetch_response(&mut self, message: BrowserMessage) -> Result<(), String> {
        let terminal = matches!(
            message,
            BrowserMessage::FetchResponseEnd(_) | BrowserMessage::FetchResponseAbort(_)
        );
        if let Some(delivery) = self.handle_fetch_message(message)? {
            self.deliver_script_fetch(delivery)?;
        }
        if terminal {
            self.complete_document_resource_preloads()?;
        }
        Ok(())
    }

    fn send_presentation(&mut self, presentation: Box<RendererPresentation>) -> Result<(), String> {
        let encode_started = std::time::Instant::now();
        let base = self
            .presented_items
            .as_ref()
            .filter(|(document, _, _)| *document == presentation.document)
            .map(|(_, revision, items)| crate::renderer_protocol::ItemBase {
                revision: *revision,
                items,
            });
        let bytes = presentation
            .encode_with_base(base)
            .map_err(|error| error.to_string())?;
        let encode_micros = encode_started
            .elapsed()
            .as_micros()
            .min(u128::from(u64::MAX)) as u64;
        if bytes.len() > MAX_RENDERER_PRESENTATION_BYTES {
            return Err("renderer presentation exceeded its byte budget".into());
        }
        let total_length = u32::try_from(bytes.len())
            .map_err(|_| "renderer presentation length overflow".to_string())?;
        self.writer
            .send_renderer(&RendererMessage::PresentationStart {
                document: presentation.document,
                revision: presentation.revision,
                total_length,
                encode_micros,
            })
            .map_err(|error| error.to_string())?;
        self.send_renderer_chunks(
            presentation.revision,
            &bytes,
            RendererMessage::PresentationChunk,
        )?;
        self.writer
            .send_renderer(&RendererMessage::PresentationEnd {
                document: presentation.document,
                revision: presentation.revision,
            })
            .map_err(|error| error.to_string())?;
        self.video_revision(presentation.document, presentation.revision);
        let RendererPresentation {
            document,
            revision,
            layout,
            ..
        } = *presentation;
        self.presented_items = Some((document, revision, layout.items));
        Ok(())
    }

    fn send_renderer_chunks(
        &mut self,
        transfer_id: u64,
        bytes: &[u8],
        message: impl Fn(TransferChunk) -> RendererMessage,
    ) -> Result<(), String> {
        const CHUNK_BYTES: usize = 1024 * 1024;
        for (index, chunk) in bytes.chunks(CHUNK_BYTES).enumerate() {
            let offset = u32::try_from(index * CHUNK_BYTES)
                .map_err(|_| "renderer transfer offset overflow".to_string())?;
            self.writer
                .send_renderer(&message(TransferChunk {
                    transfer_id,
                    offset,
                    bytes: chunk.to_vec(),
                }))
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn send_document_failure(
        &mut self,
        document: DocumentId,
        detail: String,
    ) -> Result<(), String> {
        self.retire_video();
        self.retire_streams();
        self.retire_graph_pcm(document);
        self.document.take();
        self.failed_document = Some(document);
        let detail = bounded_detail(&detail);
        self.writer
            .send_renderer(&RendererMessage::DocumentFailed { document, detail })
            .map_err(|error| error.to_string())
    }

    fn shutdown(&mut self) -> Result<(), String> {
        self.retire_video();
        self.retire_streams();
        self.retire_all_graph_pcm();
        self.document.take();
        self.incoming_document.take();
        self.writer
            .send_renderer(&RendererMessage::ShutdownComplete)
            .map_err(|error| error.to_string())?;
        self.stopping = true;
        Ok(())
    }

    fn send_protocol_diagnostic(&mut self, error: &ProtocolError) {
        self.send_diagnostic(RENDERER_DIAGNOSTIC_PROTOCOL_ERROR, &error.to_string());
    }

    fn send_diagnostic(&mut self, code: u16, detail: &str) {
        if let Ok(diagnostic) = RendererDiagnostic::new(code, bounded_detail(detail)) {
            let _ = self
                .writer
                .send_renderer(&RendererMessage::Diagnostic(diagnostic));
        }
    }
}

struct IncomingDocument {
    decoder: Option<crate::winhttp::DocumentDecoder>,
    start: DocumentStart,
    state: IncomingDocumentState,
    body: TransferAssembler,
}

fn bounded_detail(detail: &str) -> String {
    const MAX: usize = 16 * 1024;
    let (detail, truncated) = crate::limits::bounded_utf8_prefix(detail, MAX);
    if truncated {
        format!("{detail}…")
    } else {
        detail.to_string()
    }
}
