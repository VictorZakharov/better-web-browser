//! Native state and host calls for an isolated dedicated-worker realm.

use super::binding_helpers::{argument_id, argument_string, js_string};
use super::worker_runtime::WorkerPortEvent;
use super::*;
use crate::navigation::resolve_url;
use serde::Serialize;
use std::sync::Arc;
mod fetching;
mod graphics;
mod lifecycle;
mod messages;
mod tasks;

pub type WorkerSourceLoader =
    dyn Fn(&str, ScriptKind) -> Result<String, String> + Send + Sync + 'static;

pub(super) struct WorkerHostState {
    pub(super) source_url: String,
    /// The URL that requests come from: the script's, or the creator's for a `blob:` worker.
    pub(super) client_url: String,
    pub(super) creator_secure_context: bool,
    pub(super) name: String,
    pub(super) kind: ScriptKind,
    pub(super) source_loader: Arc<WorkerSourceLoader>,
    pub(super) policy: Arc<crate::fetch::csp::PolicyContainer>,
    pub(super) next_fetch_id: u32,
    pub(super) fetch_actions: Vec<ScriptFetchAction>,
    pub(super) next_database_id: u32,
    pub(super) database_actions: Vec<super::network::ScriptDatabaseAction>,
    pub(super) next_websocket_id: u32,
    pub(super) websocket_actions: Vec<super::network::ScriptWebSocketAction>,
    pub(super) messages: Vec<super::worker_message::WorkerMessage>,
    pub(super) port_events: Vec<WorkerPortEvent>,
    /// What the browser said about this shared or service worker, as JSON. Empty when dedicated.
    pub(super) service_info: String,
    pub(super) service_messages: Vec<String>,
    pub(super) console: Vec<String>,
    pub(super) compression_streams: super::host_call::compression_host::CompressionStreams,
    pub(super) text_decoders: super::text_encoding_host::TextDecoders,
    pub(super) image_frames: super::image_frames::ImageFrames,
    pub(super) audio_codecs: super::audio_codecs::AudioCodecs,
    pub(super) webgl: super::canvas_host::webgl::Contexts,
    pub(super) webgpu: super::canvas_host::webgpu::WebGpu,
    pub(super) loaded_web_fonts: Vec<crate::engine::WebFont>,
    #[cfg(windows)]
    pub(super) canvas_text: Option<super::canvas_host::text::CanvasTextFonts>,
    pub(super) video_codecs: super::video_codecs::VideoCodecs,
    pub(super) closed: bool,
    pub(super) module_evaluation_pending: bool,
    pub(super) module_evaluation_completion: Option<Result<(), String>>,
    pub(super) timers: EventLoopScheduler<u32>,
    pub(super) performance_clock: super::performance_clock::PerformanceClock,
    pub(super) timer_handles: HashMap<u32, TaskHandle>,
    pub(super) imported_script_bytes: usize,
}

impl WorkerHostState {
    pub(super) fn new(
        source_url: &str,
        creator_secure_context: bool,
        name: &str,
        kind: ScriptKind,
        source_loader: Arc<WorkerSourceLoader>,
        policy: Arc<crate::fetch::csp::PolicyContainer>,
    ) -> Self {
        #[cfg(all(test, windows))]
        {
            crate::engine::webgl::unit_test_backend::select();
            breeze_webgpu::select_software_for_tests();
        }
        Self {
            source_url: source_url.into(),
            client_url: source_url.into(),
            creator_secure_context,
            name: name.into(),
            kind,
            source_loader,
            policy,
            next_fetch_id: 1,
            fetch_actions: Vec::new(),
            next_database_id: 1,
            database_actions: Vec::new(),
            next_websocket_id: 1,
            websocket_actions: Vec::new(),
            messages: Vec::new(),
            port_events: Vec::new(),
            service_info: String::new(),
            service_messages: Vec::new(),
            console: Vec::new(),
            compression_streams: Default::default(),
            text_decoders: Default::default(),
            image_frames: Default::default(),
            audio_codecs: Default::default(),
            webgl: Default::default(),
            webgpu: Default::default(),
            loaded_web_fonts: Vec::new(),
            #[cfg(windows)]
            canvas_text: None,
            video_codecs: Default::default(),
            closed: false,
            module_evaluation_pending: false,
            module_evaluation_completion: None,
            timers: EventLoopScheduler::new(),
            performance_clock: Default::default(),
            timer_handles: HashMap::new(),
            imported_script_bytes: 0,
        }
    }

    pub(super) fn schedule_timer(&mut self, id: u32, delay: Duration, repeat: bool) {
        if let Some(previous) = self.timer_handles.remove(&id) {
            self.timers.cancel(previous);
        }
        let handle = if repeat {
            self.timers.queue_repeating_task(
                TaskSource::Timer,
                delay,
                delay.max(Duration::from_millis(1)),
                id,
            )
        } else {
            self.timers.queue_task(TaskSource::Timer, delay, id)
        };
        self.timer_handles.insert(id, handle);
    }

    pub(super) fn take_ready_timer(&mut self) -> Option<u32> {
        let mut ready = None;
        self.timers.run_one_task(|_, work| {
            if let ScheduledWork::Task(task) = work {
                ready = Some((task.payload, task.repeating));
            }
        });
        let (id, repeating) = ready?;
        if !repeating {
            self.timer_handles.remove(&id);
        }
        Some(id)
    }
}

type Handler = fn(&str, &[JsValue], &mut WorkerHostState) -> JsResult<Option<JsValue>>;

/// Each handler owns the operations it names.
const HANDLERS: &[Handler] = &[
    |operation, args, _| Ok(super::media_host::capabilities::dispatch(operation, args)),
    |operation, args, state| {
        super::text_encoding_host::text_encoding_host_call(
            operation,
            args,
            &mut state.text_decoders,
        )
    },
    |operation, args, state| {
        super::host_call::compression_host::dispatch(
            operation,
            args,
            &mut state.compression_streams,
        )
    },
    |operation, args, _| super::url_host::dispatch(operation, args),
    graphics::dispatch,
    super::worker_websocket_host::dispatch,
    tasks::dispatch,
    environment_call,
    fetching::dispatch,
    messages::dispatch,
    lifecycle::dispatch,
];

pub(super) fn dispatch_worker_host_call(
    operation: &str,
    args: &[JsValue],
    state: &mut WorkerHostState,
) -> JsResult<JsValue> {
    for handler in HANDLERS {
        if let Some(value) = handler(operation, args, state)? {
            return Ok(value);
        }
    }
    Err(JsNativeError::typ()
        .with_message(format!("unsupported Worker host operation: {operation}"))
        .into())
}

/// What a worker knows about itself and its browser.
fn environment_call(
    operation: &str,
    args: &[JsValue],
    state: &mut WorkerHostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "normalizeCssColor" => super::style_host::normalize_css_color(&argument_string(args, 1)?),
        "resolveUrl" => {
            let value = argument_string(args, 1)?;
            js_string(resolve_url(&state.source_url, &value).unwrap_or(value))
        }
        "apiBaseUrl" | "workerLocation" => js_string(state.source_url.clone()),
        "apiOriginUrl" => js_string(state.client_url.clone()),
        "workerName" => js_string(state.name.clone()),
        "hardwareConcurrency" => {
            JsValue::from(super::runtime::platform_info::hardware_concurrency() as f64)
        }
        "userAgent" => js_string(crate::branding::renderer_user_agent().to_string()),
        _ => return Ok(None),
    };
    Ok(Some(value))
}
