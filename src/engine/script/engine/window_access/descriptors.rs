//! Property descriptors that a cross-origin caller sees.
use super::*;

pub(super) fn descriptor<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    target: v8::Local<'s, v8::Object>,
    location: bool,
    key: v8::Local<'s, v8::Value>,
) -> Option<v8::Local<'s, v8::Value>> {
    if !known(scope, target, location, key) {
        deny(scope);
        return None;
    }
    let name = key.to_rust_string_lossy(scope);
    let context = target.get_creation_context(scope)?;
    let id = node_wrappers::host(context)?.borrow().document.id();
    let cache_key = v8::String::new(scope, &format!("{id:?}:{location}:{name}"))?;
    let cache = descriptor_cache(scope)?;
    let cached = cache.get(scope, cache_key.into())?;
    if cached.is_object() {
        return Some(cached);
    }
    let desc = describe(scope, target, location, key, &name)?;
    cache.set(scope, cache_key.into(), desc.into())?;
    Some(desc.into())
}

/// The caller's own descriptors of foreign properties, which keep their identity.
fn descriptor_cache<'s>(scope: &mut v8::PinScope<'s, '_>) -> Option<v8::Local<'s, v8::Map>> {
    let caller = scope.get_current_context().global(scope);
    let private_key = private(scope, "Breeze.CrossOriginDescriptors")?;
    let cached = caller.get_private(scope, private_key)?;
    if let Ok(cache) = v8::Local::<v8::Map>::try_from(cached) {
        return Some(cache);
    }
    let cache = v8::Map::new(scope);
    caller.set_private(scope, private_key, cache.into())?;
    Some(cache)
}

fn describe<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    target: v8::Local<'s, v8::Object>,
    location: bool,
    key: v8::Local<'s, v8::Value>,
    name: &str,
) -> Option<v8::Local<'s, v8::Object>> {
    let desc = v8::Object::new(scope);
    let null = v8::null(scope);
    desc.set_prototype(scope, null.into())?;
    let yes = v8::Boolean::new(scope, true).into();
    let no = v8::Boolean::new(scope, false).into();
    put(scope, desc, "configurable", yes)?;
    put(scope, desc, "enumerable", no)?;
    if method(name, location) {
        let value = function(scope, target, key, "call")?;
        describe_constant(scope, desc, value.into())?;
    } else if fallback(scope, key) || index(name).is_some() {
        let value = read(scope, target, location, key)?;
        describe_constant(scope, desc, value)?;
    } else {
        let get = if location {
            v8::undefined(scope).into()
        } else {
            function(scope, target, key, "get")?.into()
        };
        put(scope, desc, "get", get)?;
        let set = setter(scope, target, key, name)?;
        put(scope, desc, "set", set)?;
    }
    Some(desc)
}

fn describe_constant<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    desc: v8::Local<'s, v8::Object>,
    value: v8::Local<'s, v8::Value>,
) -> Option<()> {
    put(scope, desc, "value", value)?;
    let no = v8::Boolean::new(scope, false).into();
    put(scope, desc, "writable", no)
}

fn setter<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    target: v8::Local<'s, v8::Object>,
    key: v8::Local<'s, v8::Value>,
    name: &str,
) -> Option<v8::Local<'s, v8::Value>> {
    if name == "location" || name == "href" {
        return Some(function(scope, target, key, "set")?.into());
    }
    Some(v8::undefined(scope).into())
}

fn put(
    scope: &mut v8::PinScope,
    object: v8::Local<v8::Object>,
    name: &str,
    value: v8::Local<v8::Value>,
) -> Option<()> {
    let key = v8::String::new(scope, name)?;
    object.set(scope, key.into(), value)?;
    Some(())
}
