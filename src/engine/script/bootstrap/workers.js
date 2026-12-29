(() => {
    'use strict';
    const host = (...args) => __hostCall(...args);
    const urlApi = globalThis.__urlInternals;
    const objectUrlScript = globalThis.__objectUrlScript;
    delete globalThis.__objectUrlScript;
    const markTrusted = globalThis.__markTrustedEvent;
    const decodeMessage = globalThis.__deserializeWorkerPacketWithPorts;
    const workers = new Map(), clonePorts = globalThis.__clonePortBindings;
    const defineHandler = (prototype, type) => Object.defineProperty(prototype, 'on' + type, {
        configurable: true, enumerable: true,
        get() { return this['__on' + type] || null; },
        set(value) {
            const listener = '__listener' + type;
            if (this[listener]) this.removeEventListener(type, this[listener]);
            this['__on' + type] = typeof value === 'function' ? value : null;
            this[listener] = this['__on' + type] ? event => this['__on' + type]?.call(this, event) : null;
            if (this[listener]) this.addEventListener(type, this[listener]);
        }
    });
    const missingWorkerUrl = {};
    class Worker extends EventTarget {
        constructor(url = missingWorkerUrl, options = {}) {
            super();
            if (url === missingWorkerUrl) throw new TypeError('Worker requires a script URL');
            const input = urlApi.usv(trustedText('TrustedScriptURL', url, 'Worker constructor'));
            let resolvedUrl;
            try { resolvedUrl = urlApi.resolve(input); }
            catch (_) { throw new DOMException('Invalid Worker URL', 'SyntaxError'); }
            if (urlApi.parts(resolvedUrl).origin !== urlApi.origin())
                throw new DOMException('Worker scripts must be same-origin', 'SecurityError');
            const normalized = {
                type: options?.type === undefined ? 'classic' : String(options.type),
                name: options?.name === undefined ? '' : String(options.name),
                credentials: options?.credentials === undefined ? 'same-origin' : String(options.credentials)
            };
            const script = resolvedUrl.startsWith('blob:') ? objectUrlScript(resolvedUrl) : null;
            this.__id = Number(host('workerStart', resolvedUrl, JSON.stringify(normalized),
                script !== null, script ?? ''));
            this.__terminated = false;
            workers.set(this.__id, this);
        }
        postMessage(message, transfer = undefined) {
            if (this.__terminated) return;
            const transfers = clonePorts.sendingTo(this.__id, () => __cloneTransferList(transfer));
            for (const port of transfers) {
                if (!clonePorts.isPort(port)) continue;
                const {worker} = clonePorts.sendingTo(this.__id, () => clonePorts.describe(port));
                if (worker !== undefined && worker !== this.__id)
                    throw new DOMException('Ports belong to a different Worker', 'DataCloneError');
            }
            clonePorts.sendingTo(this.__id,
                () => host('workerPostMessageValue', this.__id, message, transfers));
        }
        terminate() {
            if (this.__terminated) return;
            this.__terminated = true;
            workers.delete(this.__id);
            globalThis.__workerPortBridge.terminate(this.__id);
            host('workerTerminate', this.__id);
        }
    }
    defineHandler(Worker.prototype, 'message');
    defineHandler(Worker.prototype, 'messageerror');
    defineHandler(Worker.prototype, 'error');
    globalThis.Worker = Worker;
    globalThis.__completeWorkerEvent = (id, kind, payload) => {
        const worker = workers.get(Number(id));
        if (!worker || worker.__terminated) return;
        if (kind === 'message') {
            try {
                const {data, ports} = decodeMessage(String(payload), Number(id));
                worker.dispatchEvent(markTrusted(new MessageEvent('message', {data, ports})));
            }
            catch (_) { worker.dispatchEvent(markTrusted(new MessageEvent('messageerror'))); }
        } else {
            worker.dispatchEvent(markTrusted(new ErrorEvent('error', { message: String(payload) })));
        }
    };
    globalThis.__completeWorkerPortEvent = (id, endpoint, payload, closed) =>
        globalThis.__workerPortBridge.deliver(Number(id), Number(endpoint), String(payload), !!closed);
    delete globalThis.__markTrustedEvent;
})();
