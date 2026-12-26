//! Constructed stylesheet snapshots installed on document and shadow roots.

use super::binding_helpers::{argument_id, argument_string, js_string};
use super::*;
mod owned;
use crate::engine::AdoptedStyleSheet;
use crate::limits::{
    MAX_ADOPTED_STYLESHEET_PAYLOAD_BYTES, MAX_ADOPTED_STYLESHEETS, MAX_CSS_SOURCE_BYTES,
};
pub(super) fn cssom_host_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    if let Some(value) = owned::call(operation, args, state)? {
        return Ok(Some(value));
    }
    let value = match operation {
        "stylesheetLayerNames" => layer_names(args),
        "stylesheetScopeBoundaries" => scope_boundaries(args),
        "stylesheetSource" => stylesheet_source(args, state),
        "stylesheetSameOrigin" => stylesheet_same_origin(args, state),
        "adoptedStyleSheetsSet" => set_adopted_stylesheets(args, state),
        _ => return Ok(None),
    };
    value.map(Some)
}

fn layer_names(args: &[JsValue]) -> JsResult<JsValue> {
    let prelude = argument_string(args, 1)?;
    let block = matches!(args.get(2), Some(JsValue::Boolean(true)));
    Ok(crate::engine::css::cssom_layer_names(&prelude, block)
        .map(|names| JsValue::Array(names.into_iter().map(js_string).collect()))
        .unwrap_or_else(JsValue::null))
}

fn scope_boundaries(args: &[JsValue]) -> JsResult<JsValue> {
    let prelude = argument_string(args, 1)?;
    Ok(
        crate::engine::css::stylesheet::scope_boundary_text(&prelude)
            .map(|(start, end)| {
                JsValue::Array(vec![
                    start.map_or_else(JsValue::null, js_string),
                    end.map_or_else(JsValue::null, js_string),
                ])
            })
            .unwrap_or_else(JsValue::null),
    )
}

/// The newest style sheet loaded from `url`, whose fragment is ignored.
fn loaded_stylesheet<'a>(
    state: &'a HostState,
    url: &str,
) -> Option<&'a crate::engine::css::StylesheetSource> {
    state
        .stylesheet_sources
        .iter()
        .rev()
        .find(|source| source.url() == url)
}

fn stylesheet_source(args: &[JsValue], state: &HostState) -> JsResult<JsValue> {
    let url = argument_string(args, 1)?;
    let url = url.split('#').next().unwrap_or(&url);
    Ok(loaded_stylesheet(state, url)
        .map_or_else(JsValue::null, |source| js_string(source.source.clone())))
}

fn stylesheet_same_origin(args: &[JsValue], state: &HostState) -> JsResult<JsValue> {
    let url = argument_string(args, 1)?;
    let url = url.split('#').next().unwrap_or(&url);
    // A same-origin request can redirect to a cross-origin CSS response. Rule
    // access follows the response origin, not the link's original href.
    let final_url = loaded_stylesheet(state, url).map_or(url, |source| source.base_url.as_str());
    let same_origin = crate::fetch::Origin::parse(final_url)
        .map(|origin| origin.is_same_origin(&state.document_origin))
        .unwrap_or(false);
    Ok(JsValue::from(same_origin))
}

fn set_adopted_stylesheets(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let Some(root) = state.node(argument_id(args, 1)) else {
        return Err(JsNativeError::typ()
            .with_message("adoptedStyleSheets requires a document or shadow root")
            .into());
    };
    let is_document = state
        .documents
        .borrow()
        .document_roots
        .values()
        .filter_map(std::rc::Weak::upgrade)
        .any(|document| document.id() == root.id());
    if !is_document && !matches!(root.data, NodeData::ShadowRoot(_)) {
        return Err(JsNativeError::typ()
            .with_message("adoptedStyleSheets requires a document or shadow root")
            .into());
    }
    let sheets = adopted_sheet_payloads(args.get(2))?;
    if sheets.len() > MAX_ADOPTED_STYLESHEETS {
        return Err(JsNativeError::range()
            .with_message("too many adopted stylesheets on one root")
            .into());
    }
    if sheets
        .iter()
        .any(|stylesheet| stylesheet.source.len() > MAX_CSS_SOURCE_BYTES)
    {
        return Err(JsNativeError::range()
            .with_message("constructed stylesheet exceeds the CSS source limit")
            .into());
    }
    let sheets = sheets
        .into_iter()
        .map(|stylesheet| AdoptedStyleSheet {
            base_url: stylesheet.base_url,
            media: stylesheet.media,
            source: stylesheet.source,
        })
        .collect::<Vec<_>>();
    if root.adopted_stylesheets() != sheets {
        root.set_adopted_stylesheets(sheets);
        state.record_mutation(Some(&root), MutationKind::Stylesheet);
    }
    Ok(JsValue::undefined())
}

fn adopted_sheet_payloads(value: Option<&JsValue>) -> JsResult<Vec<AdoptedStyleSheet>> {
    let Some(JsValue::Array(records)) = value else {
        return Err(JsNativeError::typ()
            .with_message("adopted stylesheet payload must be an array")
            .into());
    };
    let mut payload_bytes = 0_usize;
    let mut sheets = Vec::with_capacity(records.len());
    for record in records {
        let JsValue::Array(fields) = record else {
            return Err(invalid_adopted_sheet_payload());
        };
        let [
            JsValue::String(base_url),
            JsValue::String(media),
            JsValue::String(source),
        ] = fields.as_slice()
        else {
            return Err(invalid_adopted_sheet_payload());
        };
        payload_bytes = payload_bytes
            .saturating_add(base_url.len())
            .saturating_add(media.len())
            .saturating_add(source.len());
        if payload_bytes > MAX_ADOPTED_STYLESHEET_PAYLOAD_BYTES {
            return Err(JsNativeError::range()
                .with_message("adopted stylesheet payload exceeds the document limit")
                .into());
        }
        sheets.push(AdoptedStyleSheet {
            base_url: base_url.clone(),
            media: media.clone(),
            source: source.clone(),
        });
    }
    Ok(sheets)
}

fn invalid_adopted_sheet_payload() -> JsError {
    JsNativeError::typ()
        .with_message("adopted stylesheet entries must contain base URL, media, and source strings")
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::dom;
    use crate::engine::script::binding_helpers::js_string;

    #[test]
    fn redirected_stylesheet_rule_access_uses_the_final_response_origin() {
        let dom = dom::parse("<link rel=stylesheet href=sheet.css>");
        let mut state = HostState::new(
            dom.document.clone(),
            "https://example.com/",
            "UTF-8",
            Rc::new(module_loader::WebModuleLoader::new()),
        );
        let mut sheet = crate::engine::css::StylesheetSource::linked(
            "https://example.com/sheet.css",
            "p{color:red}".into(),
        );
        sheet.base_url = "https://cdn.test/sheet.css".into();
        state.replace_document_stylesheets(&[sheet]);
        let args = [
            JsValue::undefined(),
            js_string("https://example.com/sheet.css#fragment".into()),
        ];
        assert!(matches!(
            cssom_host_call("stylesheetSameOrigin", &args, &mut state).unwrap(),
            Some(JsValue::Boolean(false))
        ));
        assert!(matches!(
            cssom_host_call("stylesheetSource", &args, &mut state).unwrap(),
            Some(JsValue::String(_))
        ));
    }

    #[test]
    fn native_snapshot_is_bounded_and_root_owned() {
        let dom = dom::parse("<main></main>");
        let mut state = HostState::new(
            dom.document.clone(),
            "https://example.com/",
            "UTF-8",
            Rc::new(module_loader::WebModuleLoader::new()),
        );
        let document = state.id_for(&dom.document);
        let args = [
            js_string("adoptedStyleSheetsSet".to_string()),
            JsValue::from(document),
            JsValue::Array(vec![JsValue::Array(vec![
                js_string("https://example.com/".to_string()),
                js_string(String::new()),
                js_string("main{color:red}".to_string()),
            ])]),
        ];
        let value = cssom_host_call("adoptedStyleSheetsSet", &args, &mut state)
            .expect("valid stylesheet payload");

        assert!(value.is_some());
        assert_eq!(dom.document.adopted_stylesheets().len(), 1);
        assert!(state.pending_invalidation.snapshot(1).rebuild_style_rules);
    }

    #[test]
    fn native_snapshot_rejects_malformed_and_oversized_entries() {
        let malformed = JsValue::Array(vec![JsValue::Array(vec![js_string(
            "https://example.com/".to_string(),
        )])]);
        let error = adopted_sheet_payloads(Some(&malformed)).expect_err("malformed entry");
        assert!(error.to_string().starts_with("TypeError:"));

        let oversized = JsValue::Array(vec![JsValue::Array(vec![
            js_string("https://example.com/".to_string()),
            js_string(String::new()),
            js_string("x".repeat(MAX_ADOPTED_STYLESHEET_PAYLOAD_BYTES + 1)),
        ])]);
        let error = adopted_sheet_payloads(Some(&oversized)).expect_err("oversized entry");
        assert!(error.to_string().starts_with("RangeError:"));
    }
}
