// Shared workers and service workers, as a page sees them. Both outlive the page, so the browser
// process owns them and this script exchanges messages with it.
// https://html.spec.whatwg.org/multipage/workers.html#shared-workers-and-the-sharedworker-interface
// https://w3c.github.io/ServiceWorker/#serviceworkercontainer-interface
(() => {
    'use strict';
    const host = (...args) => __hostCall(...args);
    const urlApi = globalThis.__urlInternals, trusted = globalThis.__markTrustedEvent;
    const clonePorts = globalThis.__clonePortBindings, bridge = globalThis.__workerPortBridge;
    const serialize = globalThis.__serializeClone, deserialize = globalThis.__deserializeCloneWithPorts;
    const transferList = globalThis.__cloneTransferList;
    const channels = new Map(), {parse, stringify} = JSON;
    // Channel 0 asks the browser for a new channel, whose number is the reply.
    const send = (channel, message) => Number(host('workerServiceSend', channel, stringify(message)));
    globalThis.__receiveWorkerService = (channel, payload) =>
        channels.get(Number(channel))?.(parse(String(payload)));
    // A worker's key is the page's channel to it, then the worker's number on that channel.
    clonePorts.service = (key, endpoint, data) => {
        const [channel, worker] = key.split('/').map(Number);
        send(channel, {type: 'port', worker, endpoint, data});
    };
    const receivePort = (key, message) => bridge.deliver(key, message.endpoint, message.data, message.data === null);

    const {handler, worker, apply} = globalThis.__serviceWorkerObjects({
        request: message => container.request(message),
        postToWorker: (id, message, options) => container.post(id, message, options)
    });
    const scriptUrl = value => {
        const url = urlApi.resolve(urlApi.usv(value));
        return url.split('#')[0];
    };
    const workerType = value => {
        value = value === undefined ? 'classic' : String(value);
        if (value !== 'classic' && value !== 'module') throw new TypeError('Invalid worker type');
        return value === 'module';
    };

    class SharedWorker extends EventTarget {
        #port;
        constructor(url, options = {}) {
            if (!arguments.length) throw new TypeError('SharedWorker requires a script URL');
            super();
            let resolved;
            try { resolved = scriptUrl(url); }
            catch (_) { throw new DOMException('Invalid SharedWorker URL', 'SyntaxError'); }
            if (urlApi.parts(resolved).origin !== urlApi.origin())
                throw new DOMException('SharedWorker scripts must be same-origin', 'SecurityError');
            if (typeof options === 'string') options = {name: options};
            const credentials = options?.credentials === undefined ? 'same-origin' : String(options.credentials);
            if (!['omit', 'same-origin', 'include'].includes(credentials))
                throw new TypeError('Invalid SharedWorker credentials');
            const id = send(0, {type: 'sharedConnect', url: resolved, credentials,
                name: options?.name === undefined ? '' : String(options.name), module: workerType(options?.type)});
            const key = id + '/0';
            this.#port = clonePorts.receive({id: 0}, key);
            channels.set(id, message => {
                if (message.type === 'port') return receivePort(key, message);
                channels.delete(id);
                bridge.terminate(key);
                if (message.type === 'error') this.dispatchEvent(trusted(new Event('error')));
            });
        }
        get port() { return this.#port; }
    }
    handler(SharedWorker.prototype, 'error');
    Object.defineProperty(SharedWorker.prototype, Symbol.toStringTag, {value: 'SharedWorker', configurable: true});
    Object.defineProperty(globalThis, 'SharedWorker', {value: SharedWorker, writable: true, configurable: true});

    const context = String(host('serviceWorkerContext'));
    const container = {request: null, post: null};
    if (!context) {
        delete globalThis.ServiceWorker;
        delete globalThis.ServiceWorkerRegistration;
        return;
    }
    const token = {}, startController = parse(context), pending = new Map();
    let channel = 0, controller = worker(startController), nextRequest = 1, instance = null, readyPromise = null;
    let queue = [], started = false;
    const failure = error => error.name === 'TypeError' ? new TypeError(error.message)
        : new DOMException(error.message, error.name);
    const deliver = message => {
        const source = worker(message.worker);
        let event;
        try {
            const {data, ports} = deserialize(message.data, channel + '/' + message.worker.id);
            event = new MessageEvent('message', {data, ports, source, origin: urlApi.origin()});
        } catch (_) { event = new MessageEvent('messageerror', {source, origin: urlApi.origin()}); }
        instance.dispatchEvent(trusted(event));
    };
    const start = () => {
        started = true;
        const waiting = queue;
        queue = [];
        waiting.forEach(deliver);
    };
    const receive = message => {
        if (message.type === 'reply') {
            const operation = pending.get(message.request);
            pending.delete(message.request);
            if (message.error) return operation?.reject(failure(message.error));
            const value = message.registration ? apply(message.registration, true)
                : message.registrations ? message.registrations.map(record => apply(record, true))
                    : message.value ?? undefined;
            return operation?.resolve(value);
        }
        if (message.type === 'port') return receivePort(channel + '/' + message.worker, message);
        if (message.type === 'registration') return void apply(message.registration, false, message.updateFound);
        if (message.type === 'message') return started ? deliver(message) : void queue.push(message);
        if (message.type === 'controller') {
            const next = worker(message.worker);
            if (next === controller) return;
            controller = next;
            if (message.notify) instance.dispatchEvent(trusted(new Event('controllerchange')));
        }
    };
    const attach = () => {
        if (channel) return;
        channel = send(0, {type: 'attach'});
        channels.set(channel, receive);
    };
    container.request = message => {
        attach();
        return new Promise((resolve, reject) => {
            const request = nextRequest++;
            pending.set(request, {resolve, reject});
            try { send(channel, {...message, request}); }
            catch (error) { pending.delete(request); reject(error); }
        });
    };
    container.post = (id, message, options) => {
        attach();
        const key = channel + '/' + id;
        const data = clonePorts.sendingTo(key, () => serialize(message, transferList(options)));
        send(channel, {type: 'workerMessage', worker: id, data});
    };
    class ServiceWorkerContainer extends EventTarget {
        constructor(key) {
            if (key !== token) throw new TypeError('Illegal constructor');
            super();
        }
        get controller() { return controller; }
        get ready() { return readyPromise ??= container.request({type: 'ready'}); }
        async register(url, options = {}) {
            if (!arguments.length) throw new TypeError('register requires a script URL');
            const script = scriptUrl(
                trustedText('TrustedScriptURL', url, 'ServiceWorkerContainer register'));
            const scope = options?.scope === undefined ? null : scriptUrl(options.scope);
            const updateViaCache = options?.updateViaCache === undefined ? 'imports' : String(options.updateViaCache);
            if (!['imports', 'all', 'none'].includes(updateViaCache))
                throw new TypeError('Invalid updateViaCache value');
            return container.request({type: 'register', url: script, scope,
                module: workerType(options?.type), updateViaCache});
        }
        async getRegistration(url = '') {
            return container.request({type: 'getRegistration', url: scriptUrl(url)});
        }
        async getRegistrations() { return container.request({type: 'getRegistrations'}); }
        startMessages() { if (!started) start(); }
    }
    handler(ServiceWorkerContainer.prototype, 'controllerchange');
    handler(ServiceWorkerContainer.prototype, 'messageerror');
    handler(ServiceWorkerContainer.prototype, 'message');
    const onmessage = Object.getOwnPropertyDescriptor(ServiceWorkerContainer.prototype, 'onmessage');
    Object.defineProperty(ServiceWorkerContainer.prototype, 'onmessage', {...onmessage,
        set(value) { onmessage.set.call(this, value); this.startMessages(); }});
    Object.defineProperty(ServiceWorkerContainer.prototype, Symbol.toStringTag,
        {value: 'ServiceWorkerContainer', configurable: true});
    Object.defineProperty(globalThis, 'ServiceWorkerContainer',
        {value: ServiceWorkerContainer, writable: true, configurable: true});
    // Messages wait until the page has been parsed, unless script asks for them sooner.
    document.addEventListener('DOMContentLoaded', () => { if (!started) start(); }, {once: true});
    Object.defineProperty(navigator, 'serviceWorker', {
        configurable: true, enumerable: true,
        get() {
            if (!instance) { instance = new ServiceWorkerContainer(token); attach(); }
            return instance;
        }
    });
})();
