//! Public script inputs/outcomes and shared execution limits.

use super::network::ScriptDatabaseAction;
use super::network::ScriptFetchAction;
use super::network::ScriptWebSocketAction;
use super::wake_lock_host::ScriptWakeLockAction;
use super::workers::ScriptWorkerAction;
use crate::engine::dom::NodeRef;
use crate::engine::invalidation::RenderInvalidation;
use crate::fetch::{CredentialsMode, ReferrerPolicy, RequestMode};
use crate::storage::StorageWrite;
use std::time::Duration;
mod outcome;
pub use outcome::ScriptOutcome;

// Lifecycle dispatch no longer runs timers reentrantly. Six 250 ms slices retain the former
// effective 1.5 second virtual startup horizon while making the bound explicit.
pub(super) const STARTUP_TIMER_PASSES: usize = 6;
pub(super) const STARTUP_TIMER_SLICE: Duration = Duration::from_millis(250);

pub type DynamicScriptLoader<'a> =
    dyn FnMut(&str, ScriptKind, ScriptFetchOptions) -> Result<String, String> + 'a;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DynamicScriptRequest {
    /// Preparation-time element identity, independent of its shared resource URL.
    pub node: crate::engine::dom::NodeId,
    pub source_url: String,
    pub kind: ScriptKind,
    pub fetch_options: ScriptFetchOptions,
    pub integrity: String,
    /// What Content Security Policy needs to know about the element.
    pub script_source: crate::fetch::csp::ScriptSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScriptKind {
    Classic,
    Module,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScriptFetchOptions {
    pub mode: RequestMode,
    pub credentials: CredentialsMode,
    pub referrer_policy: ReferrerPolicy,
}

impl ScriptFetchOptions {
    // Keep element policy separate from generic Fetch defaults. Classic and module scripts use
    // different request modes and credentials rules:
    // https://html.spec.whatwg.org/multipage/scripting.html#fetch-a-classic-script
    pub fn for_element(
        kind: ScriptKind,
        cross_origin: Option<&str>,
        referrer_policy: Option<&str>,
    ) -> Self {
        let includes_credentials = cross_origin
            .is_some_and(|value| value.eq_ignore_ascii_case("use-credentials"))
            || kind == ScriptKind::Classic && cross_origin.is_none();
        let credentials = if includes_credentials {
            CredentialsMode::Include
        } else {
            CredentialsMode::SameOrigin
        };
        let mode = if kind == ScriptKind::Module || cross_origin.is_some() {
            RequestMode::Cors
        } else {
            RequestMode::NoCors
        };
        Self {
            mode,
            credentials,
            referrer_policy: parse_referrer_policy(referrer_policy),
        }
    }

    pub fn for_kind(kind: ScriptKind) -> Self {
        Self::for_element(kind, None, None)
    }
}

fn parse_referrer_policy(value: Option<&str>) -> ReferrerPolicy {
    match value
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "no-referrer" => ReferrerPolicy::NoReferrer,
        "no-referrer-when-downgrade" => ReferrerPolicy::NoReferrerWhenDowngrade,
        "same-origin" => ReferrerPolicy::SameOrigin,
        "origin" => ReferrerPolicy::Origin,
        "strict-origin" => ReferrerPolicy::StrictOrigin,
        "origin-when-cross-origin" => ReferrerPolicy::OriginWhenCrossOrigin,
        "unsafe-url" => ReferrerPolicy::UnsafeUrl,
        _ => ReferrerPolicy::StrictOriginWhenCrossOrigin,
    }
}

#[derive(Debug, Clone)]
pub struct ScriptInput {
    pub node: NodeRef,
    pub source_url: String,
    pub code: String,
    pub kind: ScriptKind,
    pub fetch_options: ScriptFetchOptions,
    pub finish_lifecycle: bool,
}

#[derive(Debug, Clone)]
pub struct ScriptPolicyUpdate {
    pub client: crate::fetch::RequestClient,
    pub serialized: String,
}

#[derive(Clone, Debug)]
pub struct ScriptSpeechAction {
    pub utterance_id: u64,
    pub action: crate::renderer_protocol::SpeechAction,
}

#[derive(Clone, Debug)]
pub struct ScriptNotificationAction {
    pub request_id: u64,
    pub client: crate::fetch::RequestClient,
    pub action: crate::renderer_protocol::NotificationAction,
}

#[derive(Clone, Debug)]
pub struct ScriptProtocolHandlerAction {
    pub client: crate::fetch::RequestClient,
    pub action: crate::renderer_protocol::ProtocolHandlerAction,
    pub scheme: String,
    pub template: String,
}

#[derive(Clone, Debug)]
pub struct ScriptClipboardAction {
    pub request_id: u64,
    pub client: crate::fetch::RequestClient,
    pub action: crate::renderer_protocol::ClipboardAction,
}

#[derive(Clone, Debug)]
pub struct ScriptDeviceAction {
    pub request_id: u64,
    pub client: crate::fetch::RequestClient,
    pub action: crate::renderer_protocol::DeviceAction,
}

#[derive(Clone, Debug)]
pub struct ScriptCredentialAction {
    pub request_id: u64,
    pub client: crate::fetch::RequestClient,
    pub action: crate::renderer_protocol::CredentialAction,
}

#[derive(Clone, Debug)]
pub struct ScriptFilePickerAction {
    pub request_id: u64,
    pub node: crate::engine::dom::NodeId,
    pub client: crate::fetch::RequestClient,
    pub multiple: bool,
    pub accept: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptSelectionAction {
    pub node: crate::engine::dom::NodeId,
    pub value: String,
    pub selection_start: u32,
    pub selection_end: u32,
    pub direction: crate::renderer_protocol::TextSelectionDirection,
}

#[derive(Clone, Debug)]
pub struct ScriptGeolocationAction {
    pub request_id: u64,
    pub client: crate::fetch::RequestClient,
    pub action: crate::renderer_protocol::GeolocationAction,
}

#[derive(Clone, Debug)]
pub struct ScriptMediaDeviceAction {
    pub request_id: u64,
    pub client: crate::fetch::RequestClient,
    /// None is pre-capture enumeration; Some is a browser-authorized capture intent.
    pub capture: Option<crate::renderer_protocol::MediaCaptureAction>,
}

#[derive(Clone, Debug)]
pub struct ScriptSensorAction {
    pub request_id: u64,
    pub client: crate::fetch::RequestClient,
    pub user_activation: bool,
    pub action: crate::renderer_protocol::SensorAction,
}

#[derive(Clone, Debug)]
pub struct ScriptBroadcastAction {
    pub channel_id: u64,
    pub operation: crate::renderer_protocol::BroadcastOperation,
}

#[derive(Debug, Clone)]
pub enum ScriptFontAction {
    Add {
        id: u32,
        font: crate::engine::WebFont,
    },
    Remove {
        id: u32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ScriptHistoryAction {
    Update {
        url: String,
        replace: bool,
        state: Option<String>,
        /// Viewport offset when this action ran, before later script scrolls in the task.
        scroll_y: f32,
    },
    Traverse {
        delta: i32,
    },
    SetScrollRestoration {
        mode: crate::renderer_protocol::ScrollRestorationMode,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptFullscreenAction {
    pub request_id: u64,
    pub enter: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptPointerLockAction {
    pub request_id: u64,
    /// None requests release. Element identity is namespace-checked in the renderer.
    pub target: Option<crate::engine::dom::NodeId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptMediaCommand {
    Caption {
        cues: Vec<ScriptCaptionCue>,
    },
    SetPlayback {
        playing: bool,
        volume_millis: u16,
    },
    Configure {
        volume_millis: u16,
    },
    SelectVideo {
        selected: bool,
    },
    Seek {
        position_100ns: u64,
    },
    Commit {
        mime_type: String,
        bytes: Vec<u8>,
    },
    CommitAdaptive {
        video_mime_type: String,
        video_bytes: Vec<u8>,
        audio_mime_type: String,
        audio_bytes: Vec<u8>,
    },
    AppendAdaptive {
        video_bytes: Vec<u8>,
        audio_bytes: Vec<u8>,
        /// The page no longer needs anything that ends before this time.
        retain_from_100ns: u64,
    },
    Reset,
    Reload,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptCaptionCue {
    pub text: String,
    pub line: Option<i16>,
    pub line_percent: Option<u16>,
    pub position_percent: u16,
    pub size_percent: u16,
    pub align: String,
    pub position_align: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptMediaAction {
    pub request_id: u64,
    pub node: crate::engine::dom::NodeId,
    pub command: ScriptMediaCommand,
}

#[derive(Debug, Clone)]
pub enum ScriptGraphAudioAction {
    Render {
        stream_id: u32,
        renderer: super::audio_render::AudioRenderControl,
    },
    Queue {
        stream_id: u32,
        format: crate::media_protocol::GraphPcmFormat,
        pcm: Vec<u8>,
    },
    Close {
        stream_id: u32,
    },
}

impl ScriptOutcome {
    pub(super) fn record_timing(&mut self, label: &str, elapsed: Duration) {
        if elapsed.as_millis() >= 1 {
            self.diagnostics
                .push(format!("{label} {:.3} ms", elapsed.as_secs_f64() * 1_000.0));
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct UserInputModifiers {
    pub alt: bool,
    pub control: bool,
    pub shift: bool,
    pub meta: bool,
}

#[derive(Debug, Clone)]
pub enum UserInputEvent {
    FragmentNavigation {
        url: String,
    },
    Wheel {
        target: Option<NodeRef>,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
        modifiers: UserInputModifiers,
    },
    ElementScroll {
        target: NodeRef,
    },
    Pointer {
        target: Option<NodeRef>,
        phase: &'static str,
        button: u8,
        buttons: u8,
        x: f32,
        y: f32,
        activate: bool,
        modifiers: UserInputModifiers,
    },
    Keyboard {
        target: Option<NodeRef>,
        phase: &'static str,
        key: String,
        code: String,
        key_code: u32,
        repeat: bool,
        modifiers: UserInputModifiers,
    },
    Text {
        target: NodeRef,
        value: String,
        selection_start: u32,
        selection_end: u32,
    },
    NativeText {
        target: NodeRef,
        value: String,
        selection_start: u32,
        selection_end: u32,
        input_type: &'static str,
        pre_selection: Option<(u32, u32)>,
    },
    Selection {
        target: NodeRef,
        selection_start: u32,
        selection_end: u32,
        direction: crate::renderer_protocol::TextSelectionDirection,
    },
    Focus {
        target: Option<NodeRef>,
        focused: bool,
    },
    Simple {
        target: NodeRef,
        event_type: &'static str,
        bubbles: bool,
        cancelable: bool,
    },
    ImageResource {
        target: NodeRef,
        event_type: &'static str,
        natural_width: u32,
        natural_height: u32,
    },
    Scroll {
        x: f32,
        y: f32,
    },
    Viewport {
        width: f32,
        height: f32,
        layout_width: f32,
        layout_height: f32,
        scale: f32,
    },
    Lifecycle {
        state: &'static str,
        previous: &'static str,
    },
    Fullscreen {
        request_id: u64,
        disposition: &'static str,
    },
    WakeLock {
        request_id: u64,
        disposition: &'static str,
    },
    PointerLock {
        request_id: u64,
        disposition: &'static str,
    },
    Media {
        target: NodeRef,
        request_id: u64,
        disposition: &'static str,
        current_time: f64,
        duration: f64,
        width: u32,
        height: u32,
        buffered: Option<[[f64; 2]; 2]>,
    },
    MediaSource {
        target: NodeRef,
        disposition: &'static str,
        source_url: String,
        reason: &'static str,
    },
}

#[derive(Debug, Default, Clone)]
pub struct UserInputResult {
    pub outcome: ScriptOutcome,
    pub default_allowed: bool,
    pub rejected_text: Option<RejectedTextEdit>,
}

#[derive(Debug, Clone)]
pub struct RejectedTextEdit {
    pub value: String,
    pub selection_start: u32,
    pub selection_end: u32,
}

pub(crate) fn is_classic_javascript_type(script_type: &str) -> bool {
    matches!(
        script_type.trim().to_ascii_lowercase().as_str(),
        "" | "text/javascript"
            | "application/javascript"
            | "text/ecmascript"
            | "application/ecmascript"
    )
}
