//! Shared classic/module response validation for top-level and child document scripts.
use super::super::ScriptKind;
use crate::fetch::{FetchError, FetchErrorKind, FetchResponse};

pub(crate) fn decode(
    response: FetchResponse,
    kind: ScriptKind,
) -> Result<(String, String), String> {
    if !response.is_success() {
        return Err(format!("server returned HTTP {}", response.status));
    }
    validate_script_response(&response, kind).map_err(|error| error.to_string())?;
    let bytes = response.body.as_bytes();
    let source = if kind == ScriptKind::Module {
        String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
            .into_owned()
    } else {
        crate::text_decode::decode_text(bytes, response.content_type())
    };
    Ok((response.final_url().as_str().to_owned(), source))
}
/// HTML delegates module-script MIME checking to the MIME Sniffing Standard's
/// JavaScript MIME type list. Classic scripts intentionally retain legacy behavior.
pub(crate) fn validate_script_response(
    response: &FetchResponse,
    kind: ScriptKind,
) -> Result<(), FetchError> {
    if kind != ScriptKind::Module || !response.is_success() {
        return Ok(());
    }
    if crate::fetch::is_javascript_type(response.content_type()) {
        return Ok(());
    }
    Err(FetchError::new(
        FetchErrorKind::Network,
        format!(
            "module script response has non-JavaScript MIME type `{}`",
            response.content_type().unwrap_or_default().trim()
        ),
    ))
}
