//! Convert actual backend exceptions and allocation failures into host diagnostics.
use super::{JsError, JsErrorKind};

pub(super) fn caught_error(
    scope: &mut v8::PinnedRef<'_, v8::TryCatch<v8::HandleScope>>,
    action: &str,
) -> JsError {
    let exception = scope.exception();
    let detail = exception
        .and_then(|exception| exception.to_string(scope))
        .map(|message| message.to_rust_string_lossy(scope))
        .unwrap_or_else(|| action.to_string());
    let author_fields = exception.and_then(|exception| author_fields(scope, exception));
    let detail = author_fields.map_or(detail.clone(), |fields| format!("{detail} [{fields}]"));
    let location = exception.and_then(|exception| location(scope, exception));
    JsError {
        kind: JsErrorKind::Error,
        message: location.map_or(detail.clone(), |location| format!("{detail} at {location}")),
    }
}

fn property<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    object: v8::Local<'s, v8::Object>,
    name: &str,
) -> Option<v8::Local<'s, v8::Value>> {
    let key = v8::String::new(scope, name)?;
    object.get(scope, key.into())
}

/// Closure-library errors retain constructor metadata in args[0] rather than `params`.
/// Reading that one ordinary object also makes wrapped third-party errors actionable.
fn first_argument<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    error: v8::Local<'s, v8::Object>,
) -> Option<v8::Local<'s, v8::Object>> {
    let arguments = v8::Local::<v8::Array>::try_from(property(scope, error, "args")?).ok()?;
    v8::Local::<v8::Object>::try_from(arguments.get_index(scope, 0)?).ok()
}

fn author_fields<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    exception: v8::Local<'s, v8::Value>,
) -> Option<String> {
    let error = v8::Local::<v8::Object>::try_from(exception).ok()?;
    let parameters = property(scope, error, "params")
        .and_then(|value| v8::Local::<v8::Object>::try_from(value).ok());
    let first_argument = first_argument(scope, error);
    let mut fields = Vec::new();
    for object in [parameters, first_argument].into_iter().flatten() {
        for name in ["error", "event", "originalStack", "componentStack"] {
            fields.extend(author_field(scope, object, name));
        }
    }
    (!fields.is_empty()).then(|| fields.join("; "))
}

fn author_field<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    object: v8::Local<'s, v8::Object>,
    name: &str,
) -> Option<String> {
    let value = property(scope, object, name)?;
    if value.is_null_or_undefined() {
        return None;
    }
    let value = value.to_string(scope)?.to_rust_string_lossy(scope);
    let value = value.chars().take(1_024).collect::<String>();
    (!value.is_empty()).then(|| format!("{name}={value}"))
}

fn location<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    exception: v8::Local<'s, v8::Value>,
) -> Option<String> {
    let message = v8::Exception::create_message(scope, exception);
    let resource = message
        .get_script_resource_name(scope)?
        .to_string(scope)?
        .to_rust_string_lossy(scope);
    if resource.is_empty() {
        return None;
    }
    let line = message.get_line_number(scope).unwrap_or_default();
    if line == 0 {
        return None;
    }
    let column = message.get_start_column();
    (column != usize::MAX)
        .then(|| format!("{resource}:{line}:{}", column.saturating_add(1)))
        .or_else(|| Some(format!("{resource}:{line}")))
}

pub(super) fn allocation_error(value: &str) -> JsError {
    JsError {
        kind: JsErrorKind::Range,
        message: format!("V8 could not allocate {value}"),
    }
}
