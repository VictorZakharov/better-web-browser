mod capture;
mod commands;
mod deadlines;
mod document;
mod file_picker;
mod incoming;
mod navigation;
mod peer_sockets;
mod stream;
mod video;
mod worker_service;

use self::document::{IncomingFetchBatch, IncomingPresentation};
use super::diagnostics::{
    RendererExit, RendererExitReason, RendererQueueDepths, RendererTaskTimeout, SharedDiagnostics,
};
use super::queue_depth::QueueDepth;
use super::stream::FetchStreamEvent;
use super::{RendererEvent, RendererState};
use crate::renderer_process::launcher::RendererLaunchOptions;
use crate::renderer_process::windows::{
    exit_code, final_exit_code, process_exited, process_sample, terminate_job, wait_for_process,
};
use crate::renderer_protocol::{
    BrowserMessage, DocumentId, DocumentInput, DocumentStart, DocumentState, ProtocolError,
    RendererFetchRequest, RendererMessage, RendererPresentation, RestrictionReport,
    StateSnapshotApplied, TestCommand, TransferAssembler,
};
use std::collections::{HashMap, VecDeque};
use std::os::windows::io::OwnedHandle;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(super) enum BrokerCommand {
    Ping(mpsc::Sender<Result<(), String>>),
    ProbeRestrictions {
        loopback_port: u16,
        reply: mpsc::Sender<Result<RestrictionReport, String>>,
    },
    Test(TestCommand),
    Input(DocumentInput),
    GpuCanvasPolicy {
        document: DocumentId,
        enabled: bool,
    },
    AccessibilityPolicy(bool),
    BroadcastDelivery(crate::renderer_protocol::BroadcastDelivery),
    FullscreenResponse(crate::renderer_protocol::FullscreenResponse),
    PointerLockResponse(crate::renderer_protocol::PointerLockResponse),
    WakeLockUpdate(crate::renderer_protocol::WakeLockUpdate),
    Shutdown(mpsc::Sender<Result<RendererExit, String>>),
    Terminate,
    CloseJobForTest(mpsc::Sender<Result<(), String>>),
}

pub(super) enum LifecycleCommand {
    Streaming {
        start: Box<DocumentStart>,
        state: DocumentState,
        body: super::NavigationBody,
    },
    Buffered {
        start: Box<DocumentStart>,
        state: DocumentState,
        body: Vec<u8>,
    },
    Cancel(DocumentId),
}

pub(super) struct BrokerResources {
    pub(super) diagnostics_thread: JoinHandle<()>,
    pub(super) process: OwnedHandle,
    pub(super) job: Option<OwnedHandle>,
    pub(super) media: Option<crate::media_process::launcher::MediaWorkerOwner>,
    pub(super) writer: super::outbound::Sender,
    pub(super) writer_thread: JoinHandle<()>,
    pub(super) incoming: mpsc::Receiver<Result<RendererMessage, ProtocolError>>,
    pub(super) incoming_depth: QueueDepth,
    pub(super) reader_thread: JoinHandle<()>,
    pub(super) commands: mpsc::Receiver<BrokerCommand>,
    pub(super) command_depth: QueueDepth,
    pub(super) acknowledgements: super::acknowledgements::Receiver,
    pub(super) clock: super::clock::Receiver,
    pub(super) viewport: super::viewport::Receiver,
    pub(super) state_updates: super::state_updates::Receiver,
    pub(super) lifecycle: mpsc::Receiver<LifecycleCommand>,
    pub(super) fetch_stream: mpsc::Receiver<FetchStreamEvent>,
    pub(super) fetch_responses: super::stream::responses::ResponseReceiver,
    pub(super) priority_stream: mpsc::Receiver<FetchStreamEvent>,
    pub(super) database_events: mpsc::Receiver<crate::renderer_protocol::DatabaseEvent>,
    pub(super) database_queued_bytes: Arc<std::sync::atomic::AtomicUsize>,
    pub(super) database_overflow: Arc<std::sync::atomic::AtomicBool>,
    pub(super) notification_updates: mpsc::Receiver<crate::renderer_protocol::NotificationUpdate>,
    pub(super) notification_overflow: Arc<std::sync::atomic::AtomicBool>,
    pub(super) permission_updates: mpsc::Receiver<crate::renderer_protocol::PermissionUpdate>,
    pub(super) permission_overflow: Arc<std::sync::atomic::AtomicBool>,
    pub(super) geolocation_updates: mpsc::Receiver<crate::renderer_protocol::GeolocationUpdate>,
    pub(super) geolocation_overflow: Arc<std::sync::atomic::AtomicBool>,
    pub(super) media_device_updates: mpsc::Receiver<crate::renderer_protocol::MediaDeviceUpdate>,
    pub(super) media_device_overflow: Arc<std::sync::atomic::AtomicBool>,
    pub(super) media_capture_updates: mpsc::Receiver<crate::renderer_protocol::MediaCaptureUpdate>,
    pub(super) media_capture_overflow: Arc<std::sync::atomic::AtomicBool>,
    pub(super) media_capture_frames: Arc<Mutex<super::capture_stream::FrameMailbox>>,
    pub(super) sensor_updates: mpsc::Receiver<super::stream::QueuedSensorUpdate>,
    pub(super) sensor_overflow: Arc<std::sync::atomic::AtomicBool>,
    pub(super) clipboard_updates: mpsc::Receiver<crate::renderer_protocol::ClipboardUpdate>,
    pub(super) credential_updates: mpsc::Receiver<crate::renderer_protocol::CredentialUpdate>,
    pub(super) device_updates: mpsc::Receiver<crate::renderer_protocol::DeviceUpdate>,
    pub(super) peer_socket_updates: mpsc::Receiver<crate::renderer_protocol::PeerSocketUpdate>,
    pub(super) worker_service_updates:
        mpsc::Receiver<crate::renderer_protocol::WorkerServiceUpdate>,
    pub(super) clipboard_overflow: Arc<std::sync::atomic::AtomicBool>,
    pub(super) credential_overflow: Arc<std::sync::atomic::AtomicBool>,
    pub(super) file_picker_updates: mpsc::Receiver<crate::renderer_protocol::FilePickerUpdate>,
    pub(super) file_picker_overflow: Arc<std::sync::atomic::AtomicBool>,
    pub(super) fetch_flow: Arc<super::flow::FetchFlow>,
    pub(super) events: super::events::EventSender,
    pub(super) wake: super::wake::BrokerWake,
    pub(super) shared: Arc<Mutex<SharedDiagnostics>>,
    pub(super) options: RendererLaunchOptions,
}

impl BrokerResources {
    fn release(self) {
        drop(self.writer);
        drop(self.media);
        drop(self.job);
        drop(self.process);
        let _ = self.writer_thread.join();
        let _ = self.reader_thread.join();
        let _ = self.diagnostics_thread.join();
    }
}

pub(super) fn run(resources: BrokerResources) {
    let mut broker = Broker::new(resources);
    broker.run();
}

struct Broker {
    resources: Option<BrokerResources>,
    next_ping: u64,
    last_heartbeat: Instant,
    last_sample: Instant,
    pending_pings: HashMap<u64, mpsc::Sender<Result<(), String>>>,
    pending_probe: Option<mpsc::Sender<Result<RestrictionReport, String>>>,
    shutdown_reply: Option<mpsc::Sender<Result<RendererExit, String>>>,
    shutdown_deadline: Option<Instant>,
    shutdown_acknowledged: bool,
    shutdown_expired: bool,
    document_load_deadline: Option<(DocumentId, Instant)>,
    exit_reason: Option<RendererExitReason>,
    incoming_fetch: Option<IncomingFetchBatch>,
    incoming_presentation: Option<IncomingPresentation>,
    /// The display items of the last presentation decoded, the base of the renderer's next one
    /// for that document (`ItemBase`).
    presented_items: Option<(DocumentId, u64, Vec<crate::engine::DisplayItem>)>,
    incoming_video: crate::renderer_protocol::VideoFrameAssembler,
    active_document: Option<DocumentId>,
    navigation: Option<navigation::OutgoingNavigation>,
    retired_document: Option<DocumentId>,
    outgoing_fetch: HashMap<u64, stream::OutgoingFetch>,
    fetch_response_streaming: HashMap<u64, bool>,
    outgoing_state_update: Option<OutgoingStateUpdate>,
    /// How many Fetch stream messages still go before the next document chunk; see
    /// `process_streams`.
    fetch_turn: u8,
}

impl Broker {
    fn new(resources: BrokerResources) -> Self {
        let now = Instant::now();
        Self {
            resources: Some(resources),
            next_ping: 1,
            last_heartbeat: now,
            last_sample: now,
            pending_pings: HashMap::new(),
            pending_probe: None,
            shutdown_reply: None,
            shutdown_deadline: None,
            shutdown_acknowledged: false,
            shutdown_expired: false,
            document_load_deadline: None,
            exit_reason: None,
            incoming_fetch: None,
            incoming_presentation: None,
            presented_items: None,
            incoming_video: Default::default(),
            active_document: None,
            navigation: None,
            retired_document: None,
            outgoing_fetch: HashMap::new(),
            fetch_response_streaming: HashMap::new(),
            outgoing_state_update: None,
            fetch_turn: navigation::FETCH_EVENTS_PER_DOCUMENT_CHUNK,
        }
    }

    fn run(&mut self) {
        self.resources().wake.register_current();
        loop {
            self.process_writer_failure();
            self.process_lifecycle_commands();
            self.process_state_updates();
            self.process_presentation_acknowledgement();
            self.process_viewport_update();
            self.process_commands();
            self.process_document_clock();
            self.process_messages();
            self.process_database_events();
            self.process_streams();
            self.process_notification_updates();
            self.process_permission_updates();
            self.process_geolocation_updates();
            self.process_media_device_updates();
            self.process_media_capture_updates();
            self.process_media_capture_frames();
            self.process_sensor_updates();
            self.process_clipboard_updates();
            self.process_credential_updates();
            self.process_device_updates();
            self.process_worker_service_updates();
            self.process_peer_socket_updates();
            self.process_file_picker_updates();
            if self.process_has_exited() {
                self.finish_exit();
                break;
            }
            self.enforce_deadlines();
            self.send_heartbeat();
            self.refresh_metrics();
            self.resources().wake.wait(Duration::from_millis(10));
        }
    }

    fn begin_shutdown(&mut self, reply: Option<mpsc::Sender<Result<RendererExit, String>>>) {
        if let Some(reply) = reply {
            if self.shutdown_reply.is_some() {
                let _ = reply.send(Err("renderer shutdown already pending".into()));
            } else {
                self.shutdown_reply = Some(reply);
            }
        }
        if self.shutdown_deadline.is_none() {
            if self
                .writer()
                .send_browser(&BrowserMessage::Shutdown)
                .is_err()
            {
                self.exit_reason = Some(RendererExitReason::ProtocolFailure(
                    "send renderer shutdown".into(),
                ));
                self.terminate_job(72);
            }
            self.shutdown_deadline =
                Some(Instant::now() + self.resources().options.shutdown_timeout);
        }
    }

    fn refresh_metrics(&mut self) {
        if self.last_sample.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_sample = Instant::now();
        let sample = process_sample(&self.resources().process);
        let mut shared = self.shared();
        shared.memory_evidence.observe(sample);
        shared.sample = sample;
    }

    fn protocol_failure(&mut self, error: String) {
        if self.exit_reason.is_some() {
            return;
        }
        let _ = self
            .writer()
            .send_browser(&BrowserMessage::ProtocolFailure(error.clone()));
        self.exit_reason = Some(RendererExitReason::ProtocolFailure(error));
        self.terminate_job(72);
    }

    /// Whether the process has ended. Windows signals that only after the graphics driver has
    /// freed what the process used, which took up to ten seconds on a busy machine. No code of the
    /// process runs by then and its exit code is final, so an expired shutdown goes by that code.
    fn process_has_exited(&self) -> bool {
        let process = &self.resources().process;
        process_exited(process) || self.shutdown_expired && final_exit_code(process).is_some()
    }

    fn finish_exit(&mut self) {
        let resources = self.resources.take().expect("broker resources available");
        resources.fetch_flow.clear();
        let code = exit_code(&resources.process).unwrap_or(u32::MAX);
        let default_reason = if self.shutdown_acknowledged && code == 0 {
            RendererExitReason::CleanShutdown
        } else {
            RendererExitReason::Crash
        };
        let requested_reason = resources.shared.lock().unwrap().exit_reason.clone();
        let reason = requested_reason
            .or_else(|| self.exit_reason.clone())
            .unwrap_or(default_reason);
        let uptime = resources.shared.lock().unwrap().started.elapsed();
        let exit = RendererExit {
            process_id: resources.shared.lock().unwrap().process_id,
            code,
            reason,
            uptime,
        };
        {
            let mut shared = resources.shared.lock().unwrap();
            shared.state = RendererState::Exited;
            shared.sample = process_sample(&resources.process);
            shared.memory_evidence.unavailable();
            shared.exit_reason = Some(exit.reason.clone());
            shared.exit = Some(exit.clone());
        }
        fail_pending(&mut self.pending_pings, &mut self.pending_probe);
        if let Some(reply) = self.shutdown_reply.take() {
            let _ = reply.send(Ok(exit.clone()));
        }
        let _ = resources.events.try_send(RendererEvent::Exited(exit));
        if process_exited(&resources.process) {
            resources.release();
        } else {
            // The pipes stay open as long as the process does, and their threads with them.
            let _ = std::thread::Builder::new()
                .name("breeze-renderer-reaper".into())
                .spawn(move || resources.release());
        }
    }

    fn resources(&self) -> &BrokerResources {
        self.resources.as_ref().expect("broker resources available")
    }

    fn writer(&self) -> &super::outbound::Sender {
        &self.resources().writer
    }

    fn shared(&self) -> std::sync::MutexGuard<'_, SharedDiagnostics> {
        self.resources()
            .shared
            .lock()
            .expect("renderer diagnostics lock poisoned")
    }

    fn terminate_job(&self, code: u32) {
        if let Some(job) = self.resources().job.as_ref() {
            terminate_job(job, code);
        }
    }

    fn process_writer_failure(&mut self) {
        if let Some(error) = self.writer().take_failure()
            && self.exit_reason.is_none()
        {
            // A renderer crash closes both IPC directions. The writer can observe the broken
            // pipe a few milliseconds before Windows signals the process handle, so give the
            // authoritative process-exit observation the same bounded grace period as the
            // reader path above. Otherwise an ordinary renderer crash is nondeterministically
            // mislabeled as a browser-detected IPC protocol violation.
            if wait_for_process(&self.resources().process, Duration::from_millis(100)) {
                return;
            }
            self.protocol_failure(format!("renderer IPC writer stopped: {error}"));
        }
    }

    fn emit_event(&self, event: RendererEvent) -> Result<(), ProtocolError> {
        self.resources().events.send(event)
    }

    fn note_renderer_activity(&mut self) {
        let mut shared = self.shared();
        shared.last_pong = Instant::now();
        shared.state = RendererState::Running;
    }
}

struct OutgoingStateUpdate {
    document: DocumentId,
    acknowledgement: StateSnapshotApplied,
    messages: VecDeque<BrowserMessage>,
}

fn fail_pending(
    pings: &mut HashMap<u64, mpsc::Sender<Result<(), String>>>,
    probe: &mut Option<mpsc::Sender<Result<RestrictionReport, String>>>,
) {
    for (_, reply) in pings.drain() {
        let _ = reply.send(Err("renderer exited".into()));
    }
    if let Some(reply) = probe.take() {
        let _ = reply.send(Err("renderer exited".into()));
    }
}
