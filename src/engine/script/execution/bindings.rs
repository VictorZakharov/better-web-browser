//! Browser binding initialization, including private embedder callback capture.
use super::*;

/// Hooks that the bootstrap leaves for the browser, in the order of their capture. They come
/// after the child documents exist.
const HOOKS: [(&str, &str); 11] = [
    ("__dispatchStorageEvent", "storage event dispatcher"),
    ("__dispatchBroadcastChannel", "BroadcastChannel dispatcher"),
    ("__receiveClipboardUpdate", "Clipboard completion hook"),
    ("__receiveDeviceUpdate", "device completion hook"),
    ("__receiveCredentialUpdate", "credential completion hook"),
    ("__receiveWorkerService", "worker service hook"),
    ("__receiveFilePickerUpdate", "file picker completion hook"),
    ("__receivePermissionUpdate", "permission update dispatcher"),
    ("__takeCanvasPresentation", "Canvas presentation snapshot"),
    ("__setHistoryMetrics", "history context updater"),
    ("__applyHistoryTraversal", "history traversal dispatcher"),
];

fn capture(
    context: &mut Context,
    name: &str,
    description: std::fmt::Arguments<'_>,
) -> Result<(), String> {
    context
        .capture_hook(name)
        .map_err(|error| format!("capture {description}: {error}"))
}

pub(super) fn initialize(context: &mut Context) -> Result<(), String> {
    context
        .eval(Source::from_bytes(
            super::super::bootstrap::BROWSER_BOOTSTRAP,
        ))
        .map_err(|error| format!("initialize browser bindings: {error}"))?;
    context
        .install_worker_packets()
        .map_err(|error| format!("initialize Worker clone bindings: {error}"))?;
    capture(
        context,
        "__moduleCompletionHandlers",
        format_args!("private module completion hook"),
    )?;
    for name in [
        "__parserDomChanged",
        "__releaseDetachedTrees",
        "__fontEnvironmentChanged",
        "__constructParserElement",
        "__resumeDocumentStream",
        "__setCurrentScript",
        "__dispatchNodeEvent",
        "__queuePolicyViolation",
        "__receiveMediaCaptureUpdate",
        "__receiveMediaCaptureFrame",
        "__receiveMediaCaptureAudioFrame",
        "__receivePeerConnection",
        "__completeWorkerEvent",
        "__flushAudioRender",
    ] {
        capture(context, name, format_args!("private {name} hook"))?;
    }
    context
        .install_window_bindings()
        .map_err(|error| format!("initialize window messaging: {error}"))?;
    context
        .eval(Source::from_bytes(
            "for (const frame of document.querySelectorAll('iframe')) void frame.contentWindow;",
        ))
        .map_err(|error| format!("initialize child documents: {error}"))?;
    HOOKS
        .iter()
        .try_for_each(|(name, description)| capture(context, name, format_args!("{description}")))
}
