//! Creation and replacement of a child Document's realm.
use super::*;
pub(super) fn create<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    parent: v8::Local<'s, v8::Context>,
    node: &NodeRef,
    element: v8::Local<'s, v8::Value>,
    tree: &Rc<FrameTree>,
    parent_document: NodeId,
    replacement: Option<Replacement<'s>>,
) -> Option<ChildRealm> {
    // HTML creates the initial about:blank document synchronously with connection.
    // Its origin is inherited unless the iframe's sandbox forces a unique opaque origin.
    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-browsing-context
    let initial = replacement.is_none();
    let document = replacement
        .as_ref()
        .map(|input| input.document.clone())
        .unwrap_or_else(|| {
            crate::engine::dom::parse("<!doctype html><html><head></head><body></body></html>")
                .document
        });
    let url = replacement
        .as_ref()
        .map_or("about:blank", |input| input.url.as_str());
    // A committed subframe navigation joins this renderer's visited set for `:visited`.
    crate::engine::css::selector_match::visited::record_visited_url(url);
    let host = Rc::new(RefCell::new(HostState::new(
        document,
        url,
        "UTF-8",
        Rc::new(WebModuleLoader::new()),
    )));
    host.borrow_mut().browsing_context_name = replacement
        .as_ref()
        .map(|input| Rc::clone(&input.name))
        .unwrap_or_else(|| Rc::new(RefCell::new(node.attr("name").unwrap_or_default())));
    let parent_host = super::super::node_wrappers::host(parent);
    if let Some(parent_host) = &parent_host {
        inherit_registries(&host, &parent_host.borrow(), url);
    }
    let global_template = super::super::v8_api::window_template(scope);
    let context = v8::Context::new(
        scope,
        v8::ContextOptions {
            global_template: Some(global_template),
            global_object: replacement.as_ref().map(|input| input.proxy.into()),
            ..Default::default()
        },
    );
    let inherit_origin = url.starts_with("about:");
    let parent_host = parent_host?;
    embed(&host, &parent_host, node);
    let sandbox = host.borrow().sandbox;
    let parent_origin = parent_host.borrow().document_origin.clone();
    let origin = if sandbox.opaque_origin {
        crate::fetch::Origin::opaque()
    } else if inherit_origin {
        parent_origin.clone()
    } else {
        host.borrow().document_origin.clone()
    };
    let same_origin = origin.is_same_origin(&parent_origin);
    host.borrow_mut().document_origin = origin;
    if same_origin {
        context.set_security_token(parent.get_security_token(scope));
    } else {
        share_security_token(scope, context, tree, &host);
    }
    if inherit_origin {
        inherit_fetch_state(&mut host.borrow_mut(), &parent_host.borrow());
    }
    context.set_slot(Rc::new(HostBridge::Document(Rc::downgrade(&host))));
    let opaque = host.borrow().document_origin.serialize() == "null";
    host.borrow_mut().fetch_client.opaque = opaque;
    context.set_slot(Rc::new(DocumentLifetime {
        _host: Rc::clone(&host),
    }));
    context.set_slot(Rc::new(super::super::dynamic_imports::Imports::default()));
    context.set_slot(Rc::new(super::super::worker_packets::State::default()));
    register(context, tree);
    tree.documents
        .borrow_mut()
        .insert(host.borrow().document.id(), v8::Weak::new(scope, context));
    let active = Rc::clone(&context.get_slot::<FrameLink>()?.active);
    host.borrow_mut().frame_active = Some(Rc::clone(&active));
    let (storage_dispatch, private_hooks) = {
        let top_key = v8::String::new(scope, "top")?;
        let top = parent.global(scope).get(scope, top_key.into())?;
        let scope = &mut v8::ContextScope::new(scope, context);
        install_host_call(scope, context).ok()?;
        let element = if same_origin {
            element
        } else {
            v8::null(scope).into()
        };
        set_global(scope, "__frameElement", element)?;
        run_trusted(scope, bootstrap::BROWSER_BOOTSTRAP)?;
        super::super::worker_packets::install(scope)?;
        super::super::messaging::install(scope)?;
        let parent_global = parent.global(scope);
        set_global(scope, "parent", parent_global.into())?;
        set_global(scope, "top", top)?;
        super::super::window_access::install(scope)?;
        if initial {
            complete_initial_document(scope, &host)?;
        }
        take_private_functions(scope)?
    };
    // Install code-generation restrictions after trusted bootstrap initialization.
    context.set_allow_generation_from_strings(
        context.get_slot::<HostBridge>()?.compiles_any_string()?,
    );
    Some(ChildRealm {
        element: node.clone(),
        attributes: None,
        load_notified: false,
        navigation_pending: false,
        navigation_epoch: 0,
        context: v8::Global::new(scope, context),
        _storage_dispatch: storage_dispatch,
        _private_hooks: private_hooks,
        host,
        parent_document,
        parent_host: Rc::downgrade(&parent_host),
        active,
    })
}

fn inherit_registries(host: &RefCell<HostState>, parent: &HostState, url: &str) {
    let mut state = host.borrow_mut();
    if url.starts_with("about:") {
        state.about_base_url = Some(parent.script_base_url());
    }
    state.share_document_registry(parent);
    state.fetch_identifiers = Rc::clone(&parent.fetch_identifiers);
    state.worker_identifiers = Rc::clone(&parent.worker_identifiers);
    state.script_bytes = Rc::clone(&parent.script_bytes);
    state.frame_layout = parent.frame_layout.clone();
}

/// Records the embedding element, whose sandbox attribute adds to the parent's sandbox.
fn embed(host: &RefCell<HostState>, parent_host: &Rc<RefCell<HostState>>, node: &NodeRef) {
    let sandbox = parent_host
        .borrow()
        .sandbox
        .child(node.attr("sandbox").as_deref());
    host.borrow_mut().sandbox = sandbox;
    host.borrow_mut().embedded = true;
    host.borrow_mut().frame_embedding = Some(
        crate::engine::script::host_state::frame_viewport::FrameEmbedding::new(
            Rc::downgrade(parent_host),
            node.clone(),
        ),
    );
}

/// Gives the realm the security token of a document with the same origin, if the page has one.
fn share_security_token(
    scope: &mut v8::PinScope<'_, '_>,
    context: v8::Local<v8::Context>,
    tree: &FrameTree,
    host: &RefCell<HostState>,
) {
    for owner in tree
        .documents
        .borrow()
        .values()
        .filter_map(|owner| owner.to_local(scope))
    {
        if super::super::node_wrappers::host(owner).is_some_and(|other| {
            other
                .borrow()
                .document_origin
                .is_same_origin(&host.borrow().document_origin)
        }) {
            context.set_security_token(owner.get_security_token(scope));
            break;
        }
    }
}

/// A document with an inherited origin also has the parent's fetch client and policy.
fn inherit_fetch_state(state: &mut HostState, parent_host: &HostState) {
    state.fetch_client = parent_host.fetch_client;
    state.policy = parent_host.policy.clone();
    state.inherited_url = Some(
        parent_host
            .inherited_url
            .as_ref()
            .unwrap_or(&parent_host.document_url)
            .clone(),
    );
}

fn set_global(
    scope: &mut v8::PinScope<'_, '_>,
    name: &str,
    value: v8::Local<v8::Value>,
) -> Option<bool> {
    let key = v8::String::new(scope, name)?;
    scope
        .get_current_context()
        .global(scope)
        .set(scope, key.into(), value)
}

fn run_trusted(scope: &mut v8::PinScope<'_, '_>, source: &str) -> Option<()> {
    let source = v8::String::new(scope, source)?;
    v8::Script::compile(scope, source, None)?.run(scope)?;
    Some(())
}

fn complete_initial_document(
    scope: &mut v8::PinScope<'_, '_>,
    host: &RefCell<HostState>,
) -> Option<()> {
    host.borrow_mut().document_load =
        crate::engine::script::runtime::document_lifecycle::DocumentLoad::initial_blank();
    run_trusted(
        scope,
        "__setDocumentComplete();__fontEnvironmentChanged(false)",
    )?;
    let pending = host.borrow().font_environment_pending();
    host.borrow_mut().font_environment.notified_pending = Some(pending);
    Some(())
}

/// Retain parser hooks privately too. A same-origin parent must not be
/// able to pass guessed node IDs into a child realm's wrapper cache.
const PRIVATE_HOOKS: [&str; 14] = [
    "__moduleCompletionHandlers",
    "__parserDomChanged",
    "__releaseDetachedTrees",
    "__fontEnvironmentChanged",
    "__constructParserElement",
    "__resumeDocumentStream",
    "__setCurrentScript",
    "__dispatchNodeEvent",
    "__queuePolicyViolation",
    "__receivePermissionUpdate",
    "__receiveMediaCaptureUpdate",
    "__receiveMediaCaptureFrame",
    "__receiveMediaCaptureAudioFrame",
    "__completeWorkerEvent",
];

type PrivateFunction = v8::Global<v8::Function>;

/// The storage event dispatcher and the other private hooks, no longer reachable by script.
fn take_private_functions(
    scope: &mut v8::PinScope<'_, '_>,
) -> Option<(PrivateFunction, HashMap<String, PrivateFunction>)> {
    let mut private_hooks = HashMap::new();
    for name in PRIVATE_HOOKS {
        private_hooks.insert(name.into(), take_private_function(scope, name)?);
    }
    // Match top-level initialization: author code must not obtain the private trusted
    // StorageEvent dispatcher merely by accessing a same-origin child Window.
    let storage_dispatch = take_private_function(scope, "__dispatchStorageEvent")?;
    Some((storage_dispatch, private_hooks))
}

fn take_private_function(scope: &mut v8::PinScope<'_, '_>, name: &str) -> Option<PrivateFunction> {
    let context = scope.get_current_context();
    let key = v8::String::new(scope, name)?;
    let function = context.global(scope).get(scope, key.into())?;
    let function = v8::Local::<v8::Function>::try_from(function).ok()?;
    if context.global(scope).delete(scope, key.into()) != Some(true) {
        return None;
    }
    Some(v8::Global::new(scope, function))
}
