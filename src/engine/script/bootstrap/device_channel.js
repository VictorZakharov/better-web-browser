// What Web Bluetooth and WebUSB share: requests to the browser, its answers and its events. The
// browser owns the devices; this realm names them by numbers that only work for its own origin.
globalThis.__devices = (() => {
    'use strict';
    const native = globalThis.__hostCall, trusted = globalThis.__markTrustedEvent;
    const {handlers} = globalThis.__mediaTracks;
    const context = native('deviceContext');
    if (context === 'none') {
        // Every realm's embedder captures this hook, also where the interfaces are absent.
        globalThis.__receiveDeviceUpdate = () => {};
        return null;
    }
    const pending = new Map(), listeners = new Map(), slots = new WeakMap();
    const fail = (message, name) => { throw new DOMException(message, name); };
    const token = Symbol('Device');

    const request = (api, action) => new Promise((resolve, reject) => {
        if (context === 'frame')
            fail('Access to the feature is disallowed by permissions policy.', 'SecurityError');
        const id = Number(native('deviceRequest', JSON.stringify({api, action})));
        pending.set(id, {resolve, reject});
    });
    globalThis.__receiveDeviceUpdate = payload => {
        const {id, reply} = JSON.parse(String(payload));
        if (reply.event) {
            listeners.get(reply.event.kind)?.(reply.event);
            return;
        }
        const item = pending.get(id);
        if (!item) return;
        pending.delete(id);
        if (reply.error) item.reject(new DOMException(reply.error.message, reply.error.name));
        else item.resolve(reply.value);
    };

    const dictionary = (value, name) => {
        if (value === undefined || value === null) return {};
        if (typeof value !== 'object' && typeof value !== 'function')
            throw new TypeError(`${name} must be a dictionary`);
        return value;
    };
    const integer = (value, maximum, name) => {
        const number = Number(value);
        if (!Number.isFinite(number) || Math.trunc(number) < 0 || Math.trunc(number) > maximum)
            throw new TypeError(`${name} is outside the range of 0 to ${maximum}`);
        return Math.trunc(number);
    };
    // A copy, so that the page can go on using its buffer.
    const bytes = (value, name) => {
        if (value instanceof ArrayBuffer) return new Uint8Array(value.slice(0));
        if (ArrayBuffer.isView(value))
            return new Uint8Array(value.buffer, value.byteOffset, value.byteLength).slice();
        throw new TypeError(`${name} must be an ArrayBuffer or a view of one`);
    };
    const encode = value => value.toBase64({alphabet: 'base64url', omitPadding: true});
    const decode = text => Uint8Array.fromBase64(text, {alphabet: 'base64url'});
    const view = text => new DataView(decode(text).buffer);

    // Interfaces keep what they know outside their objects, where pages cannot change it.
    const slot = object => {
        const values = slots.get(object);
        if (!values) throw new TypeError('Illegal invocation');
        return values;
    };
    const readers = (Interface, names) => {
        for (const name of names)
            Object.defineProperty(Interface.prototype, name, {
                configurable: true, enumerable: true, get() { return slot(this)[name]; }
            });
    };
    const expose = (...interfaces) => {
        for (const Interface of interfaces) {
            for (const name of Object.getOwnPropertyNames(Interface.prototype)) {
                const member = Object.getOwnPropertyDescriptor(Interface.prototype, name);
                if (name !== 'constructor' && !member.enumerable)
                    Object.defineProperty(Interface.prototype, name, {...member, enumerable: true});
            }
            Object.defineProperty(Interface.prototype, Symbol.toStringTag,
                {value: Interface.name, configurable: true});
            Object.defineProperty(globalThis, Interface.name,
                {value: Interface, writable: true, configurable: true});
        }
    };
    const guard = key => { if (key !== token) throw new TypeError('Illegal constructor'); };
    const fire = (target, event) => target.dispatchEvent(trusted(event));
    const listen = (kind, callback) => listeners.set(kind, callback);
    return {bytes, decode, dictionary, encode, expose, fail, fire, guard, handlers, integer, listen, readers,
        request, slot, slots, token, view};
})();
