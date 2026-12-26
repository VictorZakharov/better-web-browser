//! Navigation requests and session-history actions of one renderer task.

use super::*;
use crate::limits::{MAX_HISTORY_STATE_BYTES, MAX_URL_BYTES};
use crate::navigation::request::{FormPost, MAX_FORM_BODY_BYTES, NavigationOptions};
use crate::renderer_protocol::{HistoryAction, ScrollRestorationMode};

pub(super) fn encode_request(
    writer: &mut WireWriter,
    report: &RuntimeReport,
) -> Result<(), ProtocolError> {
    writer.bool(report.navigation_url.is_some());
    let Some(url) = &report.navigation_url else {
        return Ok(());
    };
    writer.string(url)?;
    let options = &report.navigation_options;
    options.validate().map_err(ProtocolError::InvalidPayload)?;
    writer.string(&options.target)?;
    writer.bool(options.noreferrer);
    writer.bool(options.replace_history);
    writer.bool(options.user_initiated);
    writer.bool(options.form_submission);
    writer.bool(options.post.is_some());
    if let Some(post) = &options.post {
        writer.string(&post.content_type)?;
        writer.bytes(&post.body)?;
    }
    Ok(())
}

pub(super) fn decode_request(
    reader: &mut WireReader<'_>,
) -> Result<(Option<String>, NavigationOptions), ProtocolError> {
    let url = reader.optional(|reader| reader.string(MAX_URL_BYTES))?;
    let options = match url {
        Some(_) => decode_options(reader)?,
        None => NavigationOptions::default(),
    };
    Ok((url, options))
}

fn decode_options(reader: &mut WireReader<'_>) -> Result<NavigationOptions, ProtocolError> {
    let options = NavigationOptions {
        target: reader.string(1024)?,
        noreferrer: reader.bool()?,
        replace_history: reader.bool()?,
        user_initiated: reader.bool()?,
        form_submission: reader.bool()?,
        post: reader.optional(decode_post)?,
    };
    options.validate().map_err(ProtocolError::InvalidPayload)?;
    Ok(options)
}

fn decode_post(reader: &mut WireReader<'_>) -> Result<FormPost, ProtocolError> {
    Ok(FormPost {
        content_type: reader.string(256)?,
        body: reader.bytes(MAX_FORM_BODY_BYTES)?,
    })
}

pub(super) fn encode_history(
    writer: &mut WireWriter,
    report: &RuntimeReport,
) -> Result<(), ProtocolError> {
    if report.history_actions.len() > MAX_RUNTIME_REPORT_ENTRIES {
        return Err(ProtocolError::InvalidPayload("history action count"));
    }
    writer.u32(report.history_actions.len() as u32);
    for action in &report.history_actions {
        encode_action(writer, action)?;
    }
    writer.bool(report.history_traversal_ack.is_some());
    if let Some(sequence) = report.history_traversal_ack {
        if sequence == 0 {
            return Err(ProtocolError::InvalidPayload(INVALID_ACKNOWLEDGEMENT));
        }
        writer.u64(sequence);
    }
    Ok(())
}

const INVALID_ACKNOWLEDGEMENT: &str = "history traversal acknowledgement";

fn encode_action(writer: &mut WireWriter, action: &HistoryAction) -> Result<(), ProtocolError> {
    match action {
        HistoryAction::Update {
            url,
            replace,
            state,
            scroll_y,
        } => {
            validate_update(url, state.as_deref(), *scroll_y)?;
            writer.u8(1);
            writer.string(url)?;
            writer.bool(*replace);
            writer.bool(state.is_some());
            if let Some(state) = state {
                writer.string(state)?;
            }
            writer.f32(*scroll_y);
        }
        HistoryAction::Traverse { delta } => {
            writer.u8(2);
            writer.i32(*delta);
        }
        HistoryAction::SetScrollRestoration { mode } => {
            writer.u8(3);
            writer.u8(mode.wire_tag());
        }
    }
    Ok(())
}

fn validate_update(url: &str, state: Option<&str>, scroll_y: f32) -> Result<(), ProtocolError> {
    if url.is_empty()
        || url.len() > MAX_URL_BYTES
        || !scroll_y.is_finite()
        || scroll_y < 0.0
        || state.is_some_and(|value| value.len() > MAX_HISTORY_STATE_BYTES)
    {
        return Err(ProtocolError::InvalidPayload("history update"));
    }
    Ok(())
}

pub(super) fn decode_history(
    reader: &mut WireReader<'_>,
) -> Result<(Vec<HistoryAction>, Option<u64>), ProtocolError> {
    let count = reader.count(MAX_RUNTIME_REPORT_ENTRIES, "history action count")?;
    let actions = reader.list(count, decode_action)?;
    let traversal_ack = reader.optional(|reader| reader.nonzero(INVALID_ACKNOWLEDGEMENT))?;
    Ok((actions, traversal_ack))
}

fn decode_action(reader: &mut WireReader<'_>) -> Result<HistoryAction, ProtocolError> {
    match reader.u8()? {
        1 => Ok(HistoryAction::Update {
            url: reader.string(MAX_URL_BYTES)?,
            replace: reader.bool()?,
            state: reader.optional(|reader| reader.string(MAX_HISTORY_STATE_BYTES))?,
            scroll_y: valid_scroll_offset(reader.f32()?, "history scroll position")?,
        }),
        2 => reader.i32().map(|delta| HistoryAction::Traverse { delta }),
        3 => reader
            .u8()
            .and_then(ScrollRestorationMode::from_wire_tag)
            .map(|mode| HistoryAction::SetScrollRestoration { mode }),
        _ => Err(ProtocolError::InvalidPayload("history action tag")),
    }
}
