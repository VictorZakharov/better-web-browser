// What a shared or a service worker has instead of a dedicated worker's single page.
// https://html.spec.whatwg.org/multipage/workers.html#shared-workers-and-the-sharedworkerglobalscope-interface
// https://w3c.github.io/ServiceWorker/#serviceworkerglobalscope-interface
(() => {
    'use strict';
    const host = (...args) => __hostCall(...args), scope = globalThis;
    const {parse, stringify} = JSON, info = String(host('workerServiceInfo'));
    if (!info) {
        delete globalThis.ServiceWorker;
        delete globalThis.ServiceWorkerRegistration;
        return;
    }
    const setup = parse(info), service = setup.kind === 'service';
    const trusted = globalThis.__markTrustedEvent, network = globalThis.__serviceWorkerFetch;
    const clonePorts = globalThis.__clonePortBindings;
    const serialize = globalThis.__serializeClone, deserialize = globalThis.__deserializeCloneWithPorts;
    const transferList = globalThis.__cloneTransferList;
    const emit = message => host('workerServiceEmit', stringify(message));
    const objects = globalThis.__serviceWorkerObjects({
        request: message => call(message),
        postToWorker: () => { throw new DOMException('A worker cannot message this worker', 'NotSupportedError'); }
    });
    const receivers = {
        port: message => clonePorts.deliver(message.client, message.endpoint, message.data),
        clientGone: message => clonePorts.forget(message.client)
    };
    globalThis.__receiveWorkerService = payload => {
        const message = parse(String(payload));
        receivers[message.type]?.(message);
    };
    clonePorts.service = (client, endpoint, data) => emit({type: 'port', client, endpoint, data});
    const globalClass = name => {
        const Interface = class { static [Symbol.hasInstance](value) { return value === scope; } };
        Object.defineProperty(Interface, 'name', {value: name});
        Object.defineProperty(scope, name, {value: Interface, writable: true, configurable: true});
    };
    globalClass('WorkerGlobalScope');
    globalClass(service ? 'ServiceWorkerGlobalScope' : 'SharedWorkerGlobalScope');
    delete scope.postMessage;

    let call;
    if (!service) {
        delete scope.ServiceWorker;
        delete scope.ServiceWorkerRegistration;
        delete scope.onmessage;
        delete scope.onmessageerror;
        objects.handler(scope, 'connect');
        receivers.connect = ({client, origin}) => {
            const port = clonePorts.adopt(client, 0);
            scope.dispatchEvent(trusted(new MessageEvent('connect', {data: '', origin, source: port, ports: [port]})));
        };
        return;
    }

    delete scope.close;
    delete scope.XMLHttpRequest;
    delete scope.onmessage;
    delete scope.onmessageerror;
    // A worker that never listens for requests is not asked about them.
    const addListener = scope.addEventListener;
    let handlesFetch = false;
    Object.defineProperty(scope, 'addEventListener', {configurable: true, writable: true,
        value: function addEventListener(type, ...rest) {
            const result = addListener(type, ...rest);
            if (String(type) === 'fetch' && !handlesFetch) { handlesFetch = true; emit({type: 'handlesFetch'}); }
            return result;
        }});
    const events = globalThis.__serviceWorkerEvents();
    for (const type of ['install', 'activate', 'fetch', 'message', 'messageerror'])
        objects.handler(scope, type);
    const calls = new Map(), token = {}, clientRecords = new WeakMap();
    let nextCall = 1;
    call = message => new Promise((resolve, reject) => {
        const request = nextCall++;
        calls.set(request, {resolve, reject});
        emit({...message, request});
    });
    receivers.reply = message => {
        const operation = calls.get(message.request);
        calls.delete(message.request);
        if (!message.error) return operation?.resolve(message.value ?? undefined);
        const {name, message: text} = message.error;
        operation?.reject(name === 'TypeError' ? new TypeError(text) : new DOMException(text, name));
    };

    const registration = objects.apply(setup.registration, true), self = objects.worker(setup.worker);
    receivers.registration = message => objects.apply(message.registration, false, message.updateFound);
    Object.defineProperties(scope, {
        registration: {configurable: true, enumerable: true, get: () => registration},
        serviceWorker: {configurable: true, enumerable: true, get: () => self}
    });
    scope.skipWaiting = () => call({type: 'skipWaiting'});

    const recordOf = client => {
        const record = clientRecords.get(client);
        if (!record) throw new TypeError('Illegal invocation');
        return record;
    };
    class Client {
        constructor(key, record) {
            if (key !== token) throw new TypeError('Illegal constructor');
            clientRecords.set(this, record);
        }
        get id() { return recordOf(this).id; }
        get url() { return recordOf(this).url; }
        get type() { return recordOf(this).kind; }
        get frameType() { return recordOf(this).frameType; }
        postMessage(message, options) {
            if (!arguments.length) throw new TypeError('postMessage requires a message');
            const {id} = recordOf(this);
            const data = clonePorts.sendingTo(id, () => serialize(message, transferList(options)));
            emit({type: 'clientMessage', client: id, data});
        }
    }
    // Moving the user's view takes a click on a notification, which no service worker gets here.
    const refuse = () => Promise.reject(new DOMException('This needs a user action', 'InvalidAccessError'));
    class WindowClient extends Client {
        get visibilityState() { return recordOf(this).visible ? 'visible' : 'hidden'; }
        get focused() { return recordOf(this).focused; }
        focus() { recordOf(this); return refuse(); }
        navigate() { recordOf(this); return Promise.reject(new TypeError('This client cannot be navigated')); }
    }
    const client = record => record ? new (record.kind === 'window' ? WindowClient : Client)(token, record) : undefined;
    class Clients {
        constructor(key) { if (key !== token) throw new TypeError('Illegal constructor'); }
        get(id) { return call({type: 'getClient', client: String(id)}).then(client); }
        matchAll(options = {}) {
            const kind = options?.type === undefined ? 'window' : String(options.type);
            if (!['window', 'worker', 'sharedworker', 'all'].includes(kind))
                return Promise.reject(new TypeError('Invalid client type'));
            return call({type: 'matchAll', kind, uncontrolled: !!options?.includeUncontrolled})
                .then(records => Object.freeze(records.map(client)));
        }
        claim() { return call({type: 'claim'}); }
        openWindow() { return refuse(); }
    }
    for (const Interface of [Client, WindowClient, Clients]) {
        Object.defineProperty(Interface.prototype, Symbol.toStringTag, {value: Interface.name, configurable: true});
        Object.defineProperty(scope, Interface.name, {value: Interface, writable: true, configurable: true});
    }
    const clients = new Clients(token);
    Object.defineProperty(scope, 'clients', {configurable: true, enumerable: true, get: () => clients});

    const done = event => ok => emit({type: 'done', event, ok});
    receivers.install = message => events.run(new events.InstallEvent('install'), done(message.event));
    receivers.activate = message => events.run(new events.ExtendableEvent('activate'), done(message.event));
    receivers.message = message => {
        const source = client(message.client);
        let event;
        try {
            const {data, ports} = deserialize(message.data, message.client.id);
            event = new events.ExtendableMessageEvent('message', {data, ports, source, origin: message.origin});
        } catch (_) {
            event = new events.ExtendableMessageEvent('messageerror', {source, origin: message.origin});
        }
        events.run(event, done(message.event));
    };

    const CHUNK_BYTES = 256 * 1024, active = new Map();
    const encode = bytes => String(host('cloneBinaryEncode', bytes));
    const sendBytes = (event, bytes) => {
        for (let start = 0; start < bytes.byteLength; start += CHUNK_BYTES)
            emit({type: 'chunk', event, data: encode(bytes.slice(start, start + CHUNK_BYTES))});
    };
    const sendResponse = async (event, response, fetching) => {
        emit({type: 'respond', event, status: response.status, headers: [...response.headers],
            url: response.url, responseType: response.type, redirected: response.redirected,
            opaque: network.opaqueToken(response)});
        if (response.type.startsWith('opaque')) return;
        if (response.__bodyBytes) {
            const bytes = response.__bodyBytes;
            response.body?.__disturb();
            sendBytes(event, bytes);
        } else {
            const reader = response.body?.getReader();
            fetching.reader = reader;
            for (;;) {
                const {value, done: ended} = await reader?.read() ?? {done: true};
                if (ended) break;
                if (!(value instanceof Uint8Array)) throw new TypeError('Body chunks must be Uint8Array values');
                sendBytes(event, value);
            }
        }
        emit({type: 'end', event});
    };
    receivers.fetch = message => {
        const {request, controller} = network.requestFromBrowser({...message.request,
            body: message.request.body === null ? null : host('cloneBinaryDecode', message.request.body)});
        let handled;
        const event = new events.FetchEvent('fetch', {request, cancelable: true, clientId: message.client,
            resultingClientId: message.resultingClient, handled: new Promise((resolve, reject) => {
                handled = {resolve, reject};
            })});
        event.handled.catch(() => {});
        const fetching = {controller, reader: null};
        active.set(message.event, fetching);
        events.run(event, done(message.event));
        events.chosen(event, request).then(response => {
            handled.resolve();
            if (!response) return emit({type: 'fallback', event: message.event});
            return sendResponse(message.event, response, fetching);
        }).catch(error => {
            handled.reject(error);
            emit({type: 'fetchError', event: message.event, message: String(error?.message ?? error)});
        }).then(() => active.delete(message.event));
    };
    receivers.abort = message => {
        const fetching = active.get(message.event);
        active.delete(message.event);
        fetching?.controller.abort();
        fetching?.reader?.cancel().catch(() => {});
    };
})();
