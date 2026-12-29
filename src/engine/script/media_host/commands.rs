//! Playback commands carried by a `mediaRequest` call, from argument 4 on.

use super::*;

/// The command that `operation` names, or `None` when it is unknown or its data is unusable.
pub(super) fn parse(operation: &str, args: &[JsValue]) -> JsResult<Option<ScriptMediaCommand>> {
    let command = match operation {
        "caption" => return caption(args),
        "playback" => ScriptMediaCommand::SetPlayback {
            playing: args.get(4).and_then(JsValue::as_boolean).unwrap_or(false),
            volume_millis: volume(args.get(5)),
        },
        "configure" => ScriptMediaCommand::Configure {
            volume_millis: volume(args.get(4)),
        },
        "select-video" => ScriptMediaCommand::SelectVideo {
            selected: args.get(4).and_then(JsValue::as_boolean).unwrap_or(false),
        },
        "seek" => seek(args),

        "reset" => ScriptMediaCommand::Reset,
        "reload" => ScriptMediaCommand::Reload,
        _ => return Ok(encoded_data(operation, args)),
    };
    Ok(Some(command))
}

/// Commands that carry encoded media.
fn encoded_data(operation: &str, args: &[JsValue]) -> Option<ScriptMediaCommand> {
    match operation {
        "commit" => commit(args),
        "commit-adaptive" | "append-adaptive" => adaptive(operation, args),
        _ => None,
    }
}

fn caption(args: &[JsValue]) -> JsResult<Option<ScriptMediaCommand>> {
    let Some(JsValue::String(json)) = args.get(4) else {
        return Ok(None);
    };
    if json.len() > 4096 {
        return Ok(None);
    }
    let cues: Vec<super::types::ScriptCaptionCue> = serde_json::from_str(json)
        .map_err(|_| JsNativeError::typ().with_message("Invalid caption cues"))?;
    if cues.len() > 4 || cues.iter().any(cue_out_of_bounds) {
        return Err(JsNativeError::typ()
            .with_message("Invalid caption cue bounds")
            .into());
    }
    Ok(Some(ScriptMediaCommand::Caption { cues }))
}

fn cue_out_of_bounds(cue: &super::types::ScriptCaptionCue) -> bool {
    cue.text.len() > 512
        || cue.position_percent > 100
        || cue.size_percent > 100
        || cue.line_percent.is_some_and(|line| line > 100)
        || !matches!(
            cue.align.as_str(),
            "start" | "center" | "end" | "left" | "right"
        )
        || !matches!(
            cue.position_align.as_str(),
            "auto" | "line-left" | "center" | "line-right"
        )
}

fn seek(args: &[JsValue]) -> ScriptMediaCommand {
    let seconds = args
        .get(4)
        .and_then(JsValue::as_number)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or_default();
    ScriptMediaCommand::Seek {
        position_100ns: (seconds * 10_000_000.0).min(u64::MAX as f64) as u64,
    }
}

fn commit(args: &[JsValue]) -> Option<ScriptMediaCommand> {
    let Some(JsValue::String(mime_type)) = args.get(4) else {
        return None;
    };
    let bytes = args.get(5).and_then(JsValue::as_bytes)?;
    if mime_type.len() > 256
        || bytes.is_empty()
        || bytes.len() > crate::limits::MAX_MEDIA_ENCODED_QUEUE_BYTES
    {
        return None;
    }
    Some(ScriptMediaCommand::Commit {
        mime_type: mime_type.clone(),
        bytes: bytes.to_vec(),
    })
}

/// Separate video and audio data, starting a stream (`commit-adaptive`) or extending it.
fn adaptive(operation: &str, args: &[JsValue]) -> Option<ScriptMediaCommand> {
    let Some(JsValue::String(video_mime_type)) = args.get(4) else {
        return None;
    };
    let video_bytes = args.get(5).and_then(JsValue::as_bytes)?;
    let Some(JsValue::String(audio_mime_type)) = args.get(6) else {
        return None;
    };
    let audio_bytes = args.get(7).and_then(JsValue::as_bytes)?;
    let encoded_bytes = video_bytes.len().checked_add(audio_bytes.len());
    let lacks_data = encoded_bytes == Some(0)
        || (operation == "commit-adaptive" && (video_bytes.is_empty() || audio_bytes.is_empty()));
    if [video_mime_type, audio_mime_type]
        .iter()
        .any(|mime_type| mime_type.len() > 256)
        || lacks_data
        || encoded_bytes.is_none_or(|bytes| bytes > crate::limits::MAX_MEDIA_ENCODED_QUEUE_BYTES)
    {
        return None;
    }
    Some(if operation == "commit-adaptive" {
        ScriptMediaCommand::CommitAdaptive {
            video_mime_type: video_mime_type.clone(),
            video_bytes: video_bytes.to_vec(),
            audio_mime_type: audio_mime_type.clone(),
            audio_bytes: audio_bytes.to_vec(),
        }
    } else {
        ScriptMediaCommand::AppendAdaptive {
            video_bytes: video_bytes.to_vec(),
            audio_bytes: audio_bytes.to_vec(),
            retain_from_100ns: args
                .get(8)
                .and_then(JsValue::as_number)
                .map_or(0, |seconds| (seconds.max(0.0) * 10_000_000.0) as u64),
        }
    })
}

fn volume(value: Option<&JsValue>) -> u16 {
    value
        .and_then(JsValue::as_number)
        .filter(|value| value.is_finite() && *value >= 0.0 && *value <= 1_000.0)
        .map(|value| value.round() as u16)
        .unwrap_or(1_000)
}
