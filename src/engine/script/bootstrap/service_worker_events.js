// The events a service worker receives. Each keeps the worker alive until its promises settle.
// https://w3c.github.io/ServiceWorker/#extendableevent-interface
globalThis.__serviceWorkerEvents = () => {
    'use strict';
    const trusted = globalThis.__markTrustedEvent, lifetimes = new WeakMap(), responses = new WeakMap();
    const NativeResponse = Response;
    const invalid = message => new DOMException(message, 'InvalidStateError');
    const settle = lifetime => {
        if (lifetime.dispatching || lifetime.pending) return;
        lifetime.finished?.(!lifetime.failed);
        lifetime.finished = null;
    };
    const extend = (lifetime, value) => {
        lifetime.pending++;
        Promise.resolve(value).then(() => {}, () => { lifetime.failed = true; })
            // A promise added by the last one's own reactions still counts.
            .then(() => {}).then(() => { lifetime.pending--; settle(lifetime); });
    };
    class ExtendableEvent extends Event {
        constructor(type, init = {}) {
            super(type, init);
            lifetimes.set(this, {pending: 0, dispatching: false, failed: false, finished: null});
        }
        waitUntil(value) {
            const lifetime = lifetimes.get(this);
            if (!this.isTrusted || !lifetime.dispatching && !lifetime.pending)
                throw invalid('The event is no longer active');
            extend(lifetime, value);
        }
    }
    class InstallEvent extends ExtendableEvent {}
    class ExtendableMessageEvent extends ExtendableEvent {
        #data;
        constructor(type, init = {}) {
            super(type, init);
            this.#data = {data: init?.data ?? null, origin: String(init?.origin ?? ''),
                lastEventId: String(init?.lastEventId ?? ''), source: init?.source ?? null,
                ports: Object.freeze([...(init?.ports ?? [])])};
        }
        get data() { return this.#data.data; }
        get origin() { return this.#data.origin; }
        get lastEventId() { return this.#data.lastEventId; }
        get source() { return this.#data.source; }
        get ports() { return this.#data.ports; }
    }
    class FetchEvent extends ExtendableEvent {
        #data;
        constructor(type, init) {
            if (!(init?.request instanceof Request)) throw new TypeError('FetchEvent requires a request');
            super(type, init);
            this.#data = {request: init.request, clientId: String(init.clientId ?? ''),
                resultingClientId: String(init.resultingClientId ?? ''),
                replacesClientId: String(init.replacesClientId ?? ''),
                preloadResponse: init.preloadResponse ?? Promise.resolve(undefined),
                handled: init.handled ?? new Promise(() => {})};
        }
        get request() { return this.#data.request; }
        get clientId() { return this.#data.clientId; }
        get resultingClientId() { return this.#data.resultingClientId; }
        get replacesClientId() { return this.#data.replacesClientId; }
        get preloadResponse() { return this.#data.preloadResponse; }
        get handled() { return this.#data.handled; }
        respondWith(value) {
            const lifetime = lifetimes.get(this);
            if (!this.isTrusted || !lifetime.dispatching) throw invalid('The event is no longer being dispatched');
            if (responses.has(this)) throw invalid('respondWith was already called');
            this.stopImmediatePropagation();
            const response = Promise.resolve(value);
            responses.set(this, response);
            extend(lifetime, response);
        }
    }
    for (const Interface of [ExtendableEvent, InstallEvent, ExtendableMessageEvent, FetchEvent]) {
        Object.defineProperty(Interface.prototype, Symbol.toStringTag, {value: Interface.name, configurable: true});
        Object.defineProperty(globalThis, Interface.name, {value: Interface, writable: true, configurable: true});
    }
    // Dispatches a browser-made event. `finished` hears whether every promise was fulfilled.
    const run = (event, finished) => {
        const lifetime = lifetimes.get(trusted(event));
        lifetime.finished = finished;
        lifetime.dispatching = true;
        try { globalThis.dispatchEvent(event); } finally { lifetime.dispatching = false; }
        settle(lifetime);
    };
    // The response script chose: null to use the network, or a rejection for a network error.
    // https://fetch.spec.whatwg.org/#concept-http-fetch lists what a request accepts.
    const chosen = async (event, request) => {
        const response = await responses.get(event);
        if (response === undefined && !responses.has(event)) {
            if (event.defaultPrevented) throw new TypeError('The fetch event was cancelled');
            return null;
        }
        if (!(response instanceof NativeResponse)) throw new TypeError('respondWith needs a Response');
        if (response.type === 'error') throw new TypeError('The service worker returned an error response');
        if (response.type === 'opaque' && request.mode !== 'no-cors')
            throw new TypeError('An opaque response cannot answer this request');
        if (response.type === 'opaqueredirect' && request.redirect !== 'manual')
            throw new TypeError('A redirect cannot answer this request');
        if (response.redirected && request.redirect !== 'follow')
            throw new TypeError('A redirected response cannot answer this request');
        if (response.bodyUsed || response.body?.locked) throw new TypeError('The response body was already used');
        return response;
    };
    return {run, chosen, ExtendableEvent, ExtendableMessageEvent, FetchEvent, InstallEvent};
};
