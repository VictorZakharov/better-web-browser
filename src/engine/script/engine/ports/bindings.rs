//! Trusted MessagePort facade installation and native endpoint operations.
use super::*;
pub(in crate::engine::script::engine) fn install(scope: &mut v8::PinScope) -> Option<()> {
    let context = scope.get_current_context();
    let tree = frames::tree(context)?;
    let document = node_wrappers::host(context)?.borrow().document.id();
    let global = context.global(scope);
    let key = v8::String::new(scope, "__nativePortBindings")?;
    let value = global.get(scope, key.into())?;
    let array = v8::Local::<v8::Array>::try_from(value).ok()?;
    let configure = v8::Local::<v8::Function>::try_from(array.get_index(scope, 0)?).ok()?;
    let create = v8::Local::<v8::Function>::try_from(array.get_index(scope, 1)?).ok()?;
    let deliver = v8::Local::<v8::Function>::try_from(array.get_index(scope, 2)?).ok()?;
    if global.delete(scope, key.into()) != Some(true) {
        return None;
    }
    tree.ports.bindings.borrow_mut().insert(
        document,
        Bindings {
            create: v8::Global::new(scope, create),
            deliver: v8::Global::new(scope, deliver),
        },
    );
    let methods = v8::Array::new(scope, 4);
    for index in 0..4 {
        let data = v8::Integer::new(scope, index as i32);
        let method = v8::Function::builder(dispatch)
            .data(data.into())
            .constructor_behavior(v8::ConstructorBehavior::Throw)
            .build(scope)?;
        methods.set_index(scope, index, method.into())?;
    }
    let receiver = v8::undefined(scope).into();
    configure.call(scope, receiver, &[methods.into()])?;
    Some(())
}

fn dispatch<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    mut result: v8::ReturnValue,
) {
    let Some(tree) = frames::tree(scope.get_current_context()) else {
        return;
    };
    let ports = &tree.ports;
    let operation = args.data().int32_value(scope).unwrap_or(-1);
    if operation == CREATE {
        if let Some(channel) = create_channel(scope, ports) {
            result.set(channel);
        }
        return;
    }
    let Some((object, id)) = receiver(scope, ports, args.get(0)) else {
        invalid(scope);
        return;
    };
    match operation {
        _ if id == 0 => {}
        CLOSE => ports.close(id),
        ENABLE => {
            if let Some(endpoint) = ports.endpoints.borrow_mut().get_mut(&id) {
                endpoint.enabled = true;
            }
        }
        _ => {
            post(scope, ports, object, id, &args);
        }
    }
}

/// The methods that `install` gives to the facade, by index. The remaining one posts.
const CREATE: i32 = 0;
const ENABLE: i32 = 2;
const CLOSE: i32 = 3;

/// The port that a method was called on. Its id is 0 when it has no endpoint any more.
fn receiver<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    ports: &Ports,
    value: v8::Local<'s, v8::Value>,
) -> Option<(v8::Local<'s, v8::Object>, u32)> {
    let object = v8::Local::<v8::Object>::try_from(value).ok()?;
    let id = id(scope, object)?;
    (id == 0 || ports.valid(scope, object) == Some(id)).then_some((object, id))
}

/// An array of two connected ports.
fn create_channel<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    ports: &Ports,
) -> Option<v8::Local<'s, v8::Value>> {
    ports.collect_retired();
    if ports.endpoints.borrow().len() > 4094 {
        throw_named(
            scope,
            "QuotaExceededError",
            "The document tree's MessagePort limit was reached",
        );
        return None;
    }
    let first = ports.next.get().checked_add(1)?;
    let second = first.checked_add(1)?;
    ports.next.set(second);
    for (id, peer) in [(first, second), (second, first)] {
        ports.endpoints.borrow_mut().insert(
            id,
            Endpoint {
                owner: None,
                peer: Some(peer),
                enabled: false,
                closed: false,
                close_event: false,
                queue: VecDeque::new(),
            },
        );
    }
    let a = ports.receive(scope, first)?;
    let b = ports.receive(scope, second)?;
    Some(v8::Array::new_with_elements(scope, &[a.into(), b.into()]).into())
}

fn post<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    ports: &Ports,
    object: v8::Local<'s, v8::Object>,
    id: u32,
    args: &v8::FunctionCallbackArguments<'s>,
) -> Option<()> {
    let transfer_value = v8::Local::new(scope, args.get(2));
    let transfers = v8::Local::<v8::Array>::try_from(transfer_value).ok()?;
    for index in 0..transfers.length() {
        if transfers.get_index(scope, index) == Some(object.into()) {
            throw_named(
                scope,
                "DataCloneError",
                "A MessagePort cannot transfer itself through its own endpoint",
            );
            return None;
        }
    }
    let value = v8::Local::new(scope, args.get(1));
    let mut data = Serialized::write(scope, value, transfers)?;
    // Getters during serialization can close, transfer or post recursively. Recheck all
    // state and quotas before committing any of this operation's transfers.
    let peer = ports
        .endpoints
        .borrow()
        .get(&id)
        .and_then(|endpoint| endpoint.peer);
    let total = ports.bytes.get().saturating_add(data.size());
    if peer.is_some_and(|peer| ports.is_full(peer)) || total > 32 * 1024 * 1024 {
        throw_named(
            scope,
            "QuotaExceededError",
            "The MessagePort queue exceeds its limit",
        );
        return None;
    }
    if !data.commit_transfers(scope) {
        return None;
    }
    peer.and_then(|peer| {
        ports
            .endpoints
            .borrow_mut()
            .get_mut(&peer)
            .map(|p| p.queue.push_back(data))
    })?;
    ports.bytes.set(total);
    Some(())
}

impl Ports {
    fn is_full(&self, id: u32) -> bool {
        self.endpoints
            .borrow()
            .get(&id)
            .is_some_and(|endpoint| endpoint.queue.len() >= 256)
    }
}
fn invalid(scope: &mut v8::PinScope) {
    let text = v8::String::new(scope, "Invalid MessagePort receiver").unwrap();
    let error = v8::Exception::type_error(scope, text);
    scope.throw_exception(error);
}
