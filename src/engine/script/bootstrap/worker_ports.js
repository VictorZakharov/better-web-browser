// A dedicated worker owns its channel endpoints. Transfer moves the wrapper to
// the document agent; only endpoint identifiers and cloned data cross threads.
// HTML § 9.4: https://html.spec.whatwg.org/multipage/web-messaging.html#message-ports
(() => {
    'use strict';
    const token = {}, endpoints = new Map(), wrappers = new WeakMap();
    const trusted = globalThis.__markTrustedEvent;
    // Ports whose other side stayed in a page. A shared or service worker has many pages, so the
    // page's key is part of the name; a dedicated worker's only page has the empty key.
    const PAGE_PORT = 0x80000000, pagePorts = new Map(), pageKey = (client, wire) => client + '|' + wire;
    let nextId = 1, destination = '';
    // Sends a message to the page that holds this endpoint, or its close when the text is null.
    const sendOut = (endpoint, serialized) => {
        if (endpoint.client) bindings.service(endpoint.client, endpoint.wire, serialized);
        else if (serialized === null) __hostCall('workerPortClosed', endpoint.wire);
        else __hostCall('workerPortPost', endpoint.wire, serialized);
    };
    const serializeFor = (client, message, list) => {
        const previous = destination;
        destination = client;
        try { return __serializeClone(message, list); } finally { destination = previous; }
    };
    const fail = () => { throw new DOMException('The MessagePort could not be transferred', 'DataCloneError'); };
    const transfers = options => {
        const source = Array.isArray(options) ? options : options?.transfer;
        if (source === undefined) return [];
        if (source === null || typeof source[Symbol.iterator] !== 'function')
            throw new TypeError('transfer must be iterable');
        return [...source];
    };
    const active = port => {
        const binding = wrappers.get(port);
        if (!binding) throw new TypeError('Invalid MessagePort receiver');
        return binding;
    };
    const deliver = (endpoint, serialized) => {
        if (endpoint.closed) return;
        if (!endpoint.enabled || endpoint.owner !== 'worker') {
            if (endpoint.queue.length < 256) endpoint.queue.push(serialized);
            return;
        }
        setTimeout(() => {
            if (endpoint.closed || endpoint.owner !== 'worker') return;
            try {
                const {data, ports} = __deserializeCloneWithPorts(serialized, endpoint.source);
                endpoint.port.dispatchEvent(trusted(new MessageEvent('message', {data, ports})));
            } catch (_) {
                endpoint.port.dispatchEvent(trusted(new MessageEvent('messageerror')));
            }
        }, 0);
    };
    const flush = endpoint => {
        while (endpoint.enabled && endpoint.owner === 'worker' && endpoint.queue.length)
            deliver(endpoint, endpoint.queue.shift());
    };
    const wrap = endpoint => {
        const port = new MessagePort(token);
        wrappers.set(port, {endpoint, detached: false});
        endpoint.port = port;
        endpoint.owner = 'worker';
        endpoint.client = '';
        flush(endpoint);
        return port;
    };
    const pair = () => {
        if (endpoints.size >= 4094) throw new DOMException('MessagePort limit reached', 'QuotaExceededError');
        const make = (id, peer) => ({id, peer, wire: id, client: '', source: '', owner: 'worker',
            enabled: false, closed: false, queue: []});
        const a = make(nextId++, nextId), b = make(nextId++, a.id);
        endpoints.set(a.id, a); endpoints.set(b.id, b);
        return [a, b];
    };
    // Entangles a new port with one that stayed in the page of this client.
    const adopt = (client, wire) => {
        const [near, far] = pair();
        Object.assign(far, {wire, client, owner: 'window'});
        near.source = client;
        pagePorts.set(pageKey(client, wire), far);
        return wrap(near);
    };
    // The page's endpoint that a message names. One page cannot name another page's.
    const pageEndpoint = (client, wire) => {
        const known = pagePorts.get(pageKey(client, wire));
        if (known) return known;
        const endpoint = endpoints.get(Number(wire));
        return endpoint?.owner === 'window' && endpoint.client === client ? endpoint : undefined;
    };
    const retire = endpoint => {
        endpoint.closed = true;
        pagePorts.delete(pageKey(endpoint.client, endpoint.wire));
    };
    class MessagePort extends EventTarget {
        constructor(key) {
            if (key !== token) throw new TypeError('Illegal constructor');
            super();
        }
        postMessage(message, options) {
            if (!arguments.length) throw new TypeError('postMessage requires a message');
            const {endpoint, detached} = active(this);
            if (detached || endpoint.closed) return;
            const list = transfers(options);
            if (list.includes(this)) fail();
            const peer = endpoints.get(endpoint.peer);
            const doomed = peer?.port && list.includes(peer.port);
            const serialized = serializeFor(peer?.client ?? '', message, list);
            if (!peer || peer.closed || doomed) return;
            if (peer.owner === 'worker') deliver(peer, serialized);
            else sendOut(peer, serialized);
        }
        start() {
            const {endpoint, detached} = active(this);
            if (!detached && !endpoint.closed) { endpoint.enabled = true; flush(endpoint); }
        }
        close() {
            const {endpoint, detached} = active(this);
            if (detached || endpoint.closed) return;
            endpoint.closed = true;
            endpoint.queue.length = 0;
            const peer = endpoints.get(endpoint.peer);
            if (peer && !peer.closed) {
                retire(peer);
                if (peer.owner === 'worker')
                    peer.port.dispatchEvent(trusted(new Event('close')));
                else sendOut(peer, null);
            }
        }
    }
    for (const type of ['message', 'messageerror', 'close']) {
        Object.defineProperty(MessagePort.prototype, 'on' + type, {
            configurable: true, enumerable: true,
            get() { return active(this)[type] ?? null; },
            set(value) {
                const binding = active(this);
                if (binding[type]) this.removeEventListener(type, binding[type]);
                binding[type] = typeof value === 'function' ? value : null;
                if (binding[type]) this.addEventListener(type, binding[type]);
                if (type === 'message') this.start();
            }
        });
    }
    class MessageChannel {
        constructor() {
            const [a, b] = pair();
            Object.defineProperties(this, {
                port1: {enumerable:true, value:wrap(a)},
                port2: {enumerable:true, value:wrap(b)}
            });
        }
    }
    Object.defineProperty(MessagePort.prototype, Symbol.toStringTag, {value:'MessagePort', configurable:true});
    Object.defineProperty(MessageChannel.prototype, Symbol.toStringTag, {value:'MessageChannel', configurable:true});
    const bindings = globalThis.__clonePortBindings = {
        isPort: value => wrappers.has(value),
        sendingTo(client, operation) {
            const previous = destination;
            destination = client;
            try { return operation(); } finally { destination = previous; }
        },
        service: null,
        adopt,
        describe: value => {
            const binding = wrappers.get(value);
            if (!binding || binding.detached || binding.endpoint.closed ||
                binding.endpoint.owner !== 'worker') return fail();
            return {id:binding.endpoint.id};
        },
        detach: value => {
            const binding = wrappers.get(value);
            if (!binding || binding.detached) return fail();
            binding.detached = true;
            binding.endpoint.owner = 'window';
            binding.endpoint.client = destination;
            binding.endpoint.port = null;
            const peer = endpoints.get(binding.endpoint.peer);
            if (peer) peer.source = destination;
        },
        receive: (descriptor, client = '') => {
            const wire = Number(descriptor.id);
            if (wire >= PAGE_PORT && !pagePorts.has(pageKey(client, wire))) return adopt(client, wire);
            const endpoint = pageEndpoint(client, wire);
            if (!endpoint || endpoint.closed) return fail();
            return wrap(endpoint);
        },
        // A page has gone, with every port it held.
        forget(client) {
            for (const endpoint of endpoints.values())
                if (endpoint.owner === 'window' && endpoint.client === client && !endpoint.closed)
                    closeFrom(client, endpoint.wire);
        }
    };
    const closeFrom = (client, wire) => {
        const source = pageEndpoint(client, wire);
        const peer = source && endpoints.get(source.peer);
        if (!peer || peer.closed) return;
        retire(source); retire(peer);
        peer.queue.length = 0;
        if (peer.owner === 'worker') peer.port.dispatchEvent(trusted(new Event('close')));
        else sendOut(peer, null);
    };
    bindings.deliver = (client, wire, serialized) => {
        if (serialized === null) return closeFrom(client, wire);
        const source = pageEndpoint(client, wire);
        const peer = source && endpoints.get(source.peer);
        if (!peer || peer.closed) return;
        peer.source = client;
        if (peer.owner === 'worker') deliver(peer, serialized);
        else sendOut(peer, serialized);
    };
    globalThis.__dispatchWorkerPortMessage = (wire, serialized) =>
        bindings.deliver('', Number(wire), String(serialized));
    globalThis.__dispatchWorkerPortClose = wire => closeFrom('', Number(wire));
    Object.assign(globalThis, {MessagePort, MessageChannel});
})();
