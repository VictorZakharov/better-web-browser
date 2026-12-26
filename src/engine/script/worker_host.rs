//! Native state and host calls for an isolated dedicated-worker realm.

use super::binding_helpers::{argument_id, argument_string, js_string};
use super::worker_runtime::WorkerPortEvent;
use super::*;
use crate::navigation::resolve_url;
use serde::Serialize;
use std::sync::Arc;
mod graphics;

pub type WorkerSourceLoader =
    dyn Fn(&str, ScriptKind) -> Result<String, String> + Send + Sync + 'static;
const MAX_WORKER_DATABASE_ACTIONS: usize = 64;
const MAX_WORKER_DATABASE_ACTION_BYTES: usize = 8 * 1024 * 1024;

pub(super) struct WorkerHostState {
    pub(super) source_url: String,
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

#[derive(Serialize)]
struct ImportedScript {
    url: String,
    code: String,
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

pub(super) fn dispatch_worker_host_call(
    operation: &str,
    args: &[JsValue],
    state: &mut WorkerHostState,
) -> JsResult<JsValue> {
    if let Some(value) = super::media_host::capabilities::dispatch(operation, args) {
        return Ok(value);
    }
    if let Some(value) = super::text_encoding_host::text_encoding_host_call(
        operation,
        args,
        &mut state.text_decoders,
    )? {
        return Ok(value);
    }
    if let Some(value) = super::host_call::compression_host::dispatch(
        operation,
        args,
        &mut state.compression_streams,
    )? {
        return Ok(value);
    }
    if let Some(value) = super::url_host::dispatch(operation, args)? {
        return Ok(value);
    }
    if let Some(value) = graphics::dispatch(operation, args, state)? {
        return Ok(value);
    }
    if let Some(value) = super::worker_websocket_host::dispatch(operation, args, state)? {
        return Ok(value);
    }
    match operation {
        "normalizeCssColor" => Ok(super::style_host::normalize_css_color(&argument_string(
            args, 1,
        )?)),
        "performanceNow" => Ok(JsValue::from(state.performance_clock.now())),
        "performanceTimeOrigin" => Ok(JsValue::from(state.performance_clock.time_origin())),
        "performanceTaskSchedule"
        | "mediaCapabilitiesTaskSchedule"
        | "fontTaskSchedule"
        | "webGpuTaskSchedule" => {
            let id = argument_id(args, 1);
            if id == 0 {
                return Err(JsNativeError::range()
                    .with_message("task identifiers must be positive integers")
                    .into());
            }
            let source = match operation {
                "performanceTaskSchedule" => TaskSource::PerformanceTimeline,
                "fontTaskSchedule" => TaskSource::FontLoading,
                "webGpuTaskSchedule" => TaskSource::WebGpu,
                _ => TaskSource::MediaElement,
            };
            let delay = if source == TaskSource::WebGpu {
                super::binding_helpers::argument_duration(args, 2)
            } else {
                Duration::ZERO
            };
            let handle = state.timers.queue_task(source, delay, id);
            state.timer_handles.insert(id, handle);
            Ok(JsValue::from(id))
        }
        "workerModuleComplete" => {
            let succeeded = args.get(2).and_then(JsValue::as_boolean).unwrap_or(false);
            let reason = argument_string(args, 3)?;
            state.module_evaluation_completion = Some(if succeeded {
                Ok(())
            } else {
                Err(if reason.is_empty() {
                    "Worker module evaluation rejected".into()
                } else {
                    reason
                })
            });
            Ok(JsValue::undefined())
        }
        "resolveUrl" => {
            let value = argument_string(args, 1)?;
            Ok(js_string(
                resolve_url(&state.source_url, &value).unwrap_or(value),
            ))
        }
        "apiBaseUrl" | "apiOriginUrl" => Ok(js_string(state.source_url.clone())),
        "workerLocation" => Ok(js_string(state.source_url.clone())),
        "workerName" => Ok(js_string(state.name.clone())),
        "hardwareConcurrency" => Ok(JsValue::from(
            super::runtime::platform_info::hardware_concurrency() as f64,
        )),
        "userAgent" => Ok(js_string(
            crate::branding::renderer_user_agent().to_string(),
        )),
        "console" => {
            let level = argument_string(args, 1)?;
            let message = argument_string(args, 2)?;
            state.console.push(format!("{level}: {message}"));
            Ok(JsValue::undefined())
        }
        "fetchStart" | "fontFetchStart" => {
            let serialized = argument_string(args, 1)?;
            let mut request =
                super::network::request_from_serialized(&state.source_url, &serialized)?;
            if operation == "fontFetchStart" {
                super::network::font_request::prepare(&mut request)?;
            }
            request.policy = state.policy.clone();
            state
                .policy
                .check_request(request.destination, request.url.as_str(), 0)
                .map_err(|error| JsNativeError::typ().with_message(error.to_string()))?;
            let id = state.next_fetch_id;
            state.next_fetch_id = state.next_fetch_id.checked_add(1).ok_or_else(|| {
                JsNativeError::range().with_message("Worker Fetch identifiers were exhausted")
            })?;
            state.fetch_actions.push(ScriptFetchAction::Start {
                id,
                request: Box::new(request),
            });
            Ok(JsValue::from(id))
        }
        "fetchBufferLimit" => Ok(JsValue::from(
            crate::limits::MAX_FETCH_STREAM_WINDOW_BYTES as u32,
        )),
        "fetchConsumed" => {
            state.fetch_actions.push(ScriptFetchAction::Consume {
                id: argument_id(args, 1),
                total: argument_id(args, 2),
            });
            Ok(JsValue::undefined())
        }
        "fetchAbort" => {
            state.fetch_actions.push(ScriptFetchAction::Abort {
                id: argument_id(args, 1),
            });
            Ok(JsValue::undefined())
        }
        "databaseRequest" => {
            let payload = argument_string(args, 1)?;
            if payload.len() > crate::limits::MAX_INDEXED_DB_IPC_BYTES {
                return Err(JsNativeError::range()
                    .with_message("Origin-storage request exceeds the browser limit")
                    .into());
            }
            let queued_bytes: usize = state
                .database_actions
                .iter()
                .map(|action| action.payload.len())
                .sum();
            if state.database_actions.len() >= MAX_WORKER_DATABASE_ACTIONS
                || queued_bytes.saturating_add(payload.len()) > MAX_WORKER_DATABASE_ACTION_BYTES
            {
                return Err(JsNativeError::range()
                    .with_message("Worker origin-storage task queue limit exceeded")
                    .into());
            }
            let id = state.next_database_id;
            state.next_database_id = id.checked_add(1).ok_or_else(|| {
                JsNativeError::range()
                    .with_message("Worker origin-storage identifiers were exhausted")
            })?;
            state
                .database_actions
                .push(super::network::ScriptDatabaseAction {
                    id,
                    // The renderer worker thread replaces this with its browser-committed client.
                    client: crate::fetch::RequestClient::default(),
                    payload,
                });
            Ok(JsValue::from(id))
        }
        "workerPost" => {
            state.messages.push(argument_string(args, 1)?.into());
            Ok(JsValue::undefined())
        }
        "workerServiceInfo" => Ok(js_string(state.service_info.clone())),
        "workerServiceEmit" => {
            let payload = argument_string(args, 1)?;
            if state.service_info.is_empty()
                || payload.len() > crate::renderer_protocol::MAX_WORKER_SERVICE_PAYLOAD_BYTES
            {
                return Err(JsNativeError::range()
                    .with_message("The worker message exceeds the browser limit")
                    .into());
            }
            state.service_messages.push(payload);
            Ok(JsValue::undefined())
        }
        "workerPortPost" => {
            state.port_events.push(WorkerPortEvent::Message {
                endpoint: argument_id(args, 1),
                serialized: argument_string(args, 2)?,
            });
            Ok(JsValue::undefined())
        }
        "workerPortClosed" => {
            state.port_events.push(WorkerPortEvent::Closed {
                endpoint: argument_id(args, 1),
            });
            Ok(JsValue::undefined())
        }
        "workerClose" => {
            state.closed = true;
            state.loaded_web_fonts.clear();
            #[cfg(windows)]
            {
                state.canvas_text = None;
            }
            state.image_frames.cancel_all();
            state.audio_codecs.cancel_all();
            state.webgl.clear();
            state.webgpu.clear();
            state.video_codecs.cancel_all();
            Ok(JsValue::undefined())
        }
        "timerSchedule" => {
            let id = argument_id(args, 1);
            let delay = super::binding_helpers::argument_duration(args, 2);
            let repeat = args.get(3).and_then(JsValue::as_boolean).unwrap_or(false);
            state.schedule_timer(id, delay, repeat);
            Ok(JsValue::from(id))
        }
        "timerCancel" => {
            let cancelled = state
                .timer_handles
                .remove(&argument_id(args, 1))
                .is_some_and(|handle| state.timers.cancel(handle));
            Ok(JsValue::from(cancelled))
        }
        "workerImportScripts" => import_scripts(args, state),
        _ => Err(JsNativeError::typ()
            .with_message(format!("unsupported Worker host operation: {operation}"))
            .into()),
    }
}

fn import_scripts(args: &[JsValue], state: &mut WorkerHostState) -> JsResult<JsValue> {
    if state.kind == ScriptKind::Module {
        return Err(JsNativeError::typ()
            .with_message("importScripts is unavailable in module workers")
            .into());
    }
    let urls: Vec<String> = serde_json::from_str(&argument_string(args, 1)?)
        .map_err(|error| JsNativeError::typ().with_message(error.to_string()))?;
    let mut scripts = Vec::new();
    for value in urls {
        let url = resolve_url(&state.source_url, &value).ok_or_else(|| {
            JsNativeError::typ().with_message(format!("invalid importScripts URL: {value}"))
        })?;
        state
            .policy
            .check_request_with_script(
                crate::fetch::RequestDestination::Script,
                &url,
                0,
                Some(&crate::fetch::csp::ScriptSource {
                    nonce: None,
                    parser_inserted: false,
                }),
            )
            .map_err(|error| JsNativeError::typ().with_message(error.to_string()))?;
        let code = (state.source_loader)(&url, ScriptKind::Classic)
            .map_err(|error| JsNativeError::error().with_message(error))?;
        if state.imported_script_bytes.saturating_add(code.len()) > MAX_SCRIPT_BYTES {
            return Err(JsNativeError::range()
                .with_message("importScripts exceeded the Worker JavaScript byte limit")
                .into());
        }
        state.imported_script_bytes += code.len();
        scripts.push(ImportedScript { url, code });
    }
    serde_json::to_string(&scripts)
        .map(js_string)
        .map_err(|error| {
            JsNativeError::error()
                .with_message(error.to_string())
                .into()
        })
}
