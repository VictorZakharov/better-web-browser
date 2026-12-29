//! Native state of Trusted Types: the brand on each trusted value, and the check that V8 makes
//! before it compiles a string for `eval` or `Function`.
use super::bridge::HostBridge;

/// Privates are shared by every realm of an isolate, and script cannot read or write them.
fn private<'s>(scope: &mut v8::PinScope<'s, '_>, name: &str) -> Option<v8::Local<'s, v8::Private>> {
    let name = v8::String::new(scope, name)?;
    Some(v8::Private::for_api(scope, Some(name)))
}

fn text_key<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    kind: v8::Local<v8::Value>,
) -> Option<v8::Local<'s, v8::Private>> {
    let kind = kind.to_rust_string_lossy(scope);
    private(scope, &format!("breeze.trusted.{kind}"))
}

const EVAL_HOOK: &str = "breeze.trusted.eval";

/// `trustedValueBrand(object, kind, text)`, `trustedValueText(value, kind)` and
/// `trustedEvalHook(function)`.
pub(super) fn dispatch(
    scope: &mut v8::PinScope,
    operation: &str,
    arguments: v8::FunctionCallbackArguments,
    mut output: v8::ReturnValue,
) {
    let _ = answer(scope, operation, &arguments, &mut output);
}

fn answer(
    scope: &mut v8::PinScope,
    operation: &str,
    arguments: &v8::FunctionCallbackArguments,
    output: &mut v8::ReturnValue,
) -> Option<()> {
    let object = v8::Local::<v8::Object>::try_from(arguments.get(1)).ok()?;
    let context = scope.get_current_context();
    match operation {
        "trustedValueBrand" => {
            let key = text_key(scope, arguments.get(2))?;
            object.set_private(scope, key, arguments.get(3))?;
        }
        "trustedValueText" => {
            let key = text_key(scope, arguments.get(2))?;
            output.set(object.get_private(scope, key)?);
        }
        // A private property, unlike a persistent handle, does not keep a closed frame alive.
        _ => {
            let key = private(scope, EVAL_HOOK)?;
            context
                .global(scope)
                .set_private(scope, key, object.into())?;
        }
    }
    Some(())
}

/// Decides on source that V8 is about to compile. V8 asks for strings only where the realm does
/// not allow all of them, and always for objects, such as a `TrustedScript`.
pub(super) fn check_generated_code<'s, 'i>(
    scope: &mut v8::PinScope<'s, 'i>,
    source: v8::Local<'s, v8::Value>,
    _is_code_like: bool,
) -> v8::ModifyCodeGenerationFromStringsResult<'s> {
    let modified_source = allowed_source(scope, source);
    v8::ModifyCodeGenerationFromStringsResult {
        codegen_allowed: modified_source.is_some(),
        modified_source: modified_source.flatten(),
    }
}

/// None refuses the source. Some(None) leaves an object that is not source as it is.
fn allowed_source<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    source: v8::Local<'s, v8::Value>,
) -> Option<Option<v8::Local<'s, v8::String>>> {
    let context = scope.get_current_context();
    if !context
        .get_slot::<HostBridge>()?
        .code_generation_allowed()?
    {
        return None;
    }
    let key = private(scope, EVAL_HOOK)?;
    let hook = context.global(scope).get_private(scope, key)?;
    let hook = v8::Local::<v8::Function>::try_from(hook).ok()?;
    let receiver = v8::undefined(scope).into();
    v8::tc_scope!(let scope, scope);
    let answer = hook.call(scope, receiver, &[source])?;
    Some(v8::Local::<v8::String>::try_from(answer).ok())
}
