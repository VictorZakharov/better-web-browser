//! Navigation effects and cancellable HTML form-navigation tasks.
use super::*;
use crate::navigation::request::{
    MAX_FORM_NAVIGATION_JSON_BYTES, MAX_PENDING_FORM_BODY_BYTES, NavigationOptions,
};

#[derive(Default)]
pub(in crate::engine::script) struct FormPlans {
    next: u32,
    plans: HashMap<u32, Plan>,
}

struct Plan {
    token: u32,
    url: String,
    options: NavigationOptions,
}

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    match operation {
        "navigate" => navigate(args, state).map(Some),
        "navigateRequest" => navigate_with_request(args, state).map(Some),
        "planFormNavigation" => plan_form_navigation(args, state).map(Some),
        "commitFormNavigation" => {
            let id = argument_id(args, 1);
            let token = argument_id(args, 2);
            if state
                .form_plans
                .plans
                .get(&id)
                .is_some_and(|plan| plan.token == token)
            {
                let plan = state.form_plans.plans.remove(&id).unwrap();
                state.navigation_url = Some(plan.url);
                state.navigation_options = plan.options;
            }
            Ok(Some(JsValue::undefined()))
        }
        _ => Ok(None),
    }
}

fn navigate(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let resolved = state.resolved_url(&argument_string(args, 1)?);
    state.navigation_url = Some(resolved.clone());
    // HTML Location-object navigate: a pre-load redirect without activation
    // replaces; a loaded document's assign/href navigation pushes history.
    state.navigation_options = NavigationOptions {
        replace_history: args.get(2).is_some_and(JsValue::to_boolean)
            || (!state.document_load.complete() && !state.user_input_active),
        user_initiated: state.user_input_active,
        ..Default::default()
    };
    Ok(js_string(resolved))
}

/// The resolved URL and the options of a navigation request. A URL with an external protocol
/// handler's scheme need not parse as a web URL when `allow_custom_scheme` is set.
fn read_request(
    args: &[JsValue],
    state: &HostState,
    allow_custom_scheme: bool,
) -> JsResult<(String, NavigationOptions)> {
    let value = argument_string(args, 1)?;
    let serialized = argument_string(args, 2)?;
    if serialized.len() > MAX_FORM_NAVIGATION_JSON_BYTES {
        return Err(JsNativeError::range()
            .with_message("form navigation request exceeds the 7 MiB JSON limit")
            .into());
    }
    let options: NavigationOptions = serde_json::from_str(&serialized).map_err(|error| {
        JsNativeError::typ().with_message(format!("invalid navigation: {error}"))
    })?;
    options
        .validate()
        .map_err(|error| JsNativeError::range().with_message(error))?;
    let resolved = state.resolved_url(&value);
    let custom_scheme = url::Url::parse(&resolved)
        .ok()
        .is_some_and(|url| crate::protocol_handlers::allowed_scheme(url.scheme()));
    if !allow_custom_scheme || !custom_scheme {
        crate::navigation::ParsedUrl::parse(&resolved)
            .map_err(|error| JsNativeError::typ().with_message(error.to_string()))?;
    }
    Ok((resolved, options))
}

fn navigate_with_request(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let (resolved, options) = read_request(args, state, true)?;
    state.navigation_url = Some(resolved.clone());
    state.navigation_options = options;
    Ok(js_string(resolved))
}

/// Keeps a submitted form's navigation until its task commits it. Returns its token, or zero
/// when policy blocks the submission.
fn plan_form_navigation(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let (resolved, mut options) = read_request(args, state, false)?;
    // Unlike links, form submissions upgrade for every host.
    let resolved = state.policy.upgraded_string(&resolved);
    if !state.policy.allows_url("form-action", &resolved, 0) {
        state.diagnose("form navigation blocked by Content Security Policy".into());
        return Ok(JsValue::from(0u32));
    }
    if state.sandbox.forms_blocked {
        state.diagnose("form navigation blocked by the document sandbox".into());
        return Ok(JsValue::from(0u32));
    }
    let id = argument_id(args, 3);
    let _form = state
        .nodes
        .get(&id)
        .filter(|node| node.tag_name() == Some("form"))
        .cloned()
        .ok_or_else(|| JsNativeError::typ().with_message("invalid form navigation owner"))?;
    // Per-form replacement models the planned-navigation task. Bound retained
    // bodies independently of the DOM budget while author script is running.
    if state.form_plans.plans.len() >= 32 && !state.form_plans.plans.contains_key(&id) {
        return Err(JsNativeError::range()
            .with_message("too many pending form navigations")
            .into());
    }
    let retained_bytes = state
        .form_plans
        .plans
        .iter()
        .filter(|(owner, _)| **owner != id)
        .map(|(_, plan)| plan.options.post.as_ref().map_or(0, |post| post.body.len()))
        .sum::<usize>();
    let new_bytes = options.post.as_ref().map_or(0, |post| post.body.len());
    if retained_bytes.saturating_add(new_bytes) > MAX_PENDING_FORM_BODY_BYTES {
        return Err(JsNativeError::range()
            .with_message("pending form submission bodies exceed the 10 MiB limit")
            .into());
    }
    state.form_plans.next =
        state.form_plans.next.checked_add(1).ok_or_else(|| {
            JsNativeError::range().with_message("form navigation tokens exhausted")
        })?;
    let token = state.form_plans.next;
    options.user_initiated = state.user_input_active;
    options.form_submission = true;
    state.form_plans.plans.insert(
        id,
        Plan {
            token,
            url: resolved,
            options,
        },
    );
    Ok(JsValue::from(token))
}
