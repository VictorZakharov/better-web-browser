//! Script result and input types shared with the renderer and app layers.

pub(crate) use super::types::is_classic_javascript_type;
pub use super::types::{
    DynamicScriptLoader, DynamicScriptRequest, ScriptBroadcastAction, ScriptCaptionCue,
    ScriptClipboardAction, ScriptCredentialAction, ScriptDeviceAction, ScriptFetchOptions,
    ScriptFontAction, ScriptFullscreenAction, ScriptGeolocationAction, ScriptGraphAudioAction,
    ScriptHistoryAction, ScriptInput, ScriptKind, ScriptMediaAction, ScriptMediaCommand,
    ScriptMediaDeviceAction, ScriptNotificationAction, ScriptOutcome, ScriptPointerLockAction,
    ScriptProtocolHandlerAction, ScriptSelectionAction, ScriptSensorAction, ScriptSpeechAction,
    UserInputEvent, UserInputModifiers, UserInputResult,
};
pub use super::wake_lock_host::ScriptWakeLockAction;
pub use super::worker_host::WorkerSourceLoader;
pub use super::workers::{LocalWorkerScript, ScriptWorkerAction};
