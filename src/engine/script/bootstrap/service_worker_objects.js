// ServiceWorker and ServiceWorkerRegistration, as both pages and service workers see them. The
// browser process owns the registrations and sends a complete snapshot after each change.
// https://w3c.github.io/ServiceWorker/#serviceworkerregistration-interface
globalThis.__serviceWorkerObjects = (host) => {
    'use strict';
    const {request, postToWorker} = host;
    const token = {}, slots = new WeakMap(), workers = new Map(), registrations = new Map();
    const trusted = globalThis.__markTrustedEvent;
    const slot = object => {
        const state = slots.get(object);
        if (!state) throw new TypeError('Illegal invocation');
        return state;
    };
    const handler = (prototype, type) => {
        const callbacks = new WeakMap();
        Object.defineProperty(prototype, 'on' + type, {
            configurable: true, enumerable: true,
            get() { return callbacks.get(this) ?? null; },
            set(value) {
                if (!callbacks.has(this)) this.addEventListener(type,
                    event => callbacks.get(this)?.call(this, event));
                callbacks.set(this, typeof value === 'function' ? value : null);
            }
        });
    };
    class ServiceWorker extends EventTarget {
        constructor(key, state) {
            if (key !== token) throw new TypeError('Illegal constructor');
            super(); slots.set(this, state);
        }
        get scriptURL() { return slot(this).url; }
        get state() { return slot(this).state; }
        postMessage(message, options) {
            if (!arguments.length) throw new TypeError('postMessage requires a message');
            postToWorker(slot(this).id, message, options);
        }
    }
    class ServiceWorkerRegistration extends EventTarget {
        constructor(key, state) {
            if (key !== token) throw new TypeError('Illegal constructor');
            super(); slots.set(this, state);
        }
        get installing() { return slot(this).installing; }
        get waiting() { return slot(this).waiting; }
        get active() { return slot(this).active; }
        get scope() { return slot(this).scope; }
        get updateViaCache() { return slot(this).updateViaCache; }
        update() {
            return Promise.resolve().then(() => request({type: 'update', registration: slot(this).id}))
                .then(() => this);
        }
        unregister() {
            return Promise.resolve().then(() => request({type: 'unregister', registration: slot(this).id}));
        }
    }
    handler(ServiceWorker.prototype, 'statechange');
    handler(ServiceWorker.prototype, 'error');
    handler(ServiceWorkerRegistration.prototype, 'updatefound');
    for (const Interface of [ServiceWorker, ServiceWorkerRegistration]) {
        Object.defineProperty(Interface.prototype, Symbol.toStringTag, {value: Interface.name, configurable: true});
        Object.defineProperty(globalThis, Interface.name, {value: Interface, writable: true, configurable: true});
    }
    const worker = record => {
        if (!record) return null;
        let object = workers.get(record.id);
        if (!object) workers.set(record.id, object = new ServiceWorker(token, {...record}));
        return object;
    };
    const setState = (object, state) => {
        if (!object || slot(object).state === state) return;
        slot(object).state = state;
        object.dispatchEvent(trusted(new Event('statechange')));
    };
    // Applies a snapshot. An object that script already holds changes; others are not made here
    // unless a caller asks for one.
    const apply = (record, create, updateFound = false) => {
        let registration = registrations.get(record.id);
        if (!registration) {
            if (!create) return null;
            registration = new ServiceWorkerRegistration(token, {id: record.id, scope: record.scope});
            registrations.set(record.id, registration);
        }
        const state = slot(registration), before = [state.installing, state.waiting, state.active];
        state.updateViaCache = record.updateViaCache;
        for (const name of ['installing', 'waiting', 'active']) state[name] = worker(record[name]);
        const after = [state.installing, state.waiting, state.active];
        if (updateFound)
            registration.dispatchEvent(trusted(new Event('updatefound')));
        for (const name of ['installing', 'waiting', 'active'])
            if (record[name]) setState(workers.get(record[name].id), record[name].state);
        for (const old of before) if (old && !after.includes(old)) {
            setState(old, 'redundant');
            workers.delete(slot(old).id);
        }
        return registration;
    };
    return {worker, apply, handler};
};
