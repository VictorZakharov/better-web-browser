// Private MessagePort facades. Native endpoints own entanglement and queued clones;
// author properties cannot forge an endpoint or expose another realm's callbacks.
(() => {
    const token = {}, handlers = new WeakMap(), remote = new WeakMap(), received = new Map();
    const trusted = globalThis.__markTrustedEvent;
    const EventConstructor = MessageEvent;
    // A port made by this page and sent to a worker stays here, out of the page's reach, and
    // relays its messages. Its identifier has the high bit, which a worker's own ports never use.
    const PAGE_PORT = 0x80000000, pageIds = new WeakMap(), moved = new WeakMap(), relays = new Map();
    let native, nextPagePort = PAGE_PORT, destination = null;
    const keyOf = (worker, id) => worker + ':' + id;
    const isKey = value => Number.isSafeInteger(value) || typeof value === 'string';
    // Sends a message to a worker's port, or its close when the payload is null.
    const sendTo = (worker, id, payload) => {
        if (typeof worker === 'string') bindings.service(worker, id, payload);
        else if (payload === null) __hostCall('workerPortClose', worker, id);
        else __hostCall('workerPortPostMessage', worker, id, payload);
    };
    const serializeFor = (worker, value, list) => {
        const previous = destination;
        destination = worker;
        try { return __serializeClone(value, list); } finally { destination = previous; }
    };
    const transfers = options => {
        const source = Array.isArray(options) ? options : options?.transfer;
        if (source === undefined) return [];
        if (source === null || typeof source[Symbol.iterator] !== 'function')
            throw new TypeError('transfer must be iterable');
        return [...source];
    };
    class MessagePort extends EventTarget {
        constructor(key) {
            if (key !== token) throw new TypeError('Illegal constructor');
            super(); handlers.set(this, {});
        }
        postMessage(value, options) {
            if (!arguments.length) throw new TypeError('postMessage requires a message');
            if (moved.has(this)) return;
            const endpoint = remote.get(this);
            if (endpoint) {
                if (!endpoint.detached && !endpoint.closed) {
                    const list = transfers(options);
                    if (list.includes(this))
                        throw new DOMException('A port cannot transfer itself', 'DataCloneError');
                    for (const port of list) {
                        if (remote.has(port) && remote.get(port).worker !== endpoint.worker)
                            throw new DOMException('Ports belong to different Workers', 'DataCloneError');
                    }
                    sendTo(endpoint.worker, endpoint.id, serializeFor(endpoint.worker, value, list));
                }
                return;
            }
            native[1](this, value, transfers(options));
        }
        start() {
            if (moved.has(this)) return;
            const endpoint = remote.get(this);
            if (!endpoint) return native[2](this);
            if (endpoint.detached || endpoint.closed) return;
            endpoint.enabled = true;
            while (endpoint.queue.length) dispatchRemote(this, endpoint, endpoint.queue.shift());
        }
        close() {
            if (moved.has(this)) return;
            const endpoint = remote.get(this);
            if (!endpoint) return native[3](this);
            if (endpoint.detached || endpoint.closed) return;
            endpoint.closed = true;
            endpoint.queue.length = 0;
            received.delete(endpoint.worker + ':' + endpoint.id);
            sendTo(endpoint.worker, endpoint.id, null);
        }
    }
    for (const type of ['message', 'messageerror', 'close']) {
        Object.defineProperty(MessagePort.prototype, 'on' + type, {
            configurable: true, enumerable: true,
            get() { return handlers.get(this)?.[type] ?? null; },
            set(value) {
                const state = handlers.get(this);
                if (!state) throw new TypeError('Invalid MessagePort receiver');
                if (state[type]) this.removeEventListener(type, state[type]);
                state[type] = typeof value === 'function' ? value : null;
                if (state[type]) this.addEventListener(type, state[type]);
                if (type === 'message') this.start();
            }
        });
    }
    class MessageChannel {
        constructor() {
            const pair = native[0]();
            Object.defineProperties(this, {
                port1: {enumerable: true, value: pair[0]},
                port2: {enumerable: true, value: pair[1]}
            });
        }
    }
    Object.defineProperty(MessagePort.prototype, Symbol.toStringTag, {value:'MessagePort', configurable:true});
    Object.defineProperty(MessageChannel.prototype, Symbol.toStringTag, {value:'MessageChannel', configurable:true});
    const dispatchRemote = (port, endpoint, item) => {
        if (item.closed) {
            endpoint.closed = true;
            port.dispatchEvent(trusted(new Event('close')));
            return;
        }
        try {
            const {data, ports} = __deserializeCloneWithPorts(item.payload, endpoint.worker);
            port.dispatchEvent(trusted(new EventConstructor('message', {data, ports, origin:'', source:null})));
        } catch (_) { port.dispatchEvent(trusted(new Event('messageerror'))); }
    };
    const receive = (descriptor, worker) => {
        worker ??= descriptor.worker;
        if (!isKey(worker) || !Number.isSafeInteger(descriptor.id) ||
            (descriptor.worker !== undefined && descriptor.worker !== worker))
            throw new DOMException('Invalid port', 'DataCloneError');
        const key = worker + ':' + descriptor.id;
        if (received.has(key)) throw new DOMException('Port is already owned', 'DataCloneError');
        const port = new MessagePort(token);
        const endpoint = {worker, id:descriptor.id, enabled:false, closed:false, detached:false, queue:[]};
        remote.set(port, endpoint);
        received.set(key, port);
        return port;
    };
    // Moves a page's own port to a worker. Messages that arrive for it are sent on.
    const move = port => {
        const relay = {worker: destination, id: pageIds.get(port)};
        moved.set(port, relay);
        relays.set(keyOf(relay.worker, relay.id), port);
        native[2](port);
    };
    const relayOut = (port, relay, data, ports, closed) => {
        if (closed) {
            relays.delete(keyOf(relay.worker, relay.id));
            sendTo(relay.worker, relay.id, null);
            return;
        }
        try { sendTo(relay.worker, relay.id, serializeFor(relay.worker, data, ports)); }
        catch (_) { /* The message holds something that cannot enter a worker. */ }
    };
    const relayIn = (port, worker, payload, closed) => {
        if (closed) { relays.delete(keyOf(worker, moved.get(port).id)); native[3](port); return; }
        try {
            const {data, ports} = __deserializeCloneWithPorts(payload, worker);
            native[1](port, data, ports);
        } catch (_) { /* A worker's port cannot pass through a page's channel. */ }
    };
    const bindings = globalThis.__clonePortBindings = {
        isPort: value => value instanceof MessagePort,
        // Runs an operation whose serialized ports are going to this worker.
        sendingTo(worker, operation) {
            const previous = destination;
            destination = worker;
            try { return operation(); } finally { destination = previous; }
        },
        service: null,
        describe: value => {
            if (!remote.has(value) && destination !== null && !moved.has(value)) {
                if (!pageIds.has(value)) pageIds.set(value, nextPagePort++);
                return {id: pageIds.get(value)};
            }
            const endpoint = remote.get(value);
            if (!endpoint || endpoint.detached || endpoint.closed)
                throw new DOMException('The MessagePort cannot be transferred to this Worker', 'DataCloneError');
            return {id:endpoint.id, worker:endpoint.worker};
        },
        detach: value => {
            if (!remote.has(value) && destination !== null && !moved.has(value)) return move(value);
            const endpoint = remote.get(value);
            if (!endpoint || endpoint.detached) throw new DOMException('Detached MessagePort', 'DataCloneError');
            endpoint.detached = true;
            received.delete(endpoint.worker + ':' + endpoint.id);
        },
        receive
    };
    globalThis.__workerPortBridge = {
        deliver(worker, id, payload, closed) {
            const relay = relays.get(keyOf(worker, id));
            if (relay) return relayIn(relay, worker, payload, closed);
            const port = received.get(worker + ':' + id);
            if (!port) return;
            const endpoint = remote.get(port), item = {payload, closed};
            if (!endpoint || endpoint.detached || endpoint.closed) return;
            if (!endpoint.enabled && !closed) {
                if (endpoint.queue.length < 256) endpoint.queue.push(item);
            } else dispatchRemote(port, endpoint, item);
        },
        terminate(worker) {
            for (const [key, port] of relays)
                if (moved.get(port).worker === worker) { relays.delete(key); native[3](port); }
            for (const [key, port] of received) {
                const endpoint = remote.get(port);
                if (endpoint?.worker !== worker) continue;
                endpoint.closed = true;
                endpoint.queue.length = 0;
                received.delete(key);
                port.dispatchEvent(trusted(new Event('close')));
            }
        }
    };
    globalThis.__nativePortBindings = [
        functions => { native = functions; },
        () => new MessagePort(token),
        (port, data, ports, closed) => moved.has(port)
            ? relayOut(port, moved.get(port), data, ports, closed)
            : port.dispatchEvent(trusted(closed ? new Event('close')
                : new EventConstructor('message', {data, ports, origin:'', source:null})))
    ];
    Object.assign(globalThis, {MessagePort, MessageChannel});
})();
