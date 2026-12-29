(() => {
    'use strict';
    const host = (...args) => __hostCall(...args);
    const markTrusted = globalThis.__markTrustedEvent;
    const decodeMessage = globalThis.__deserializeWorkerPacketWithPorts;
    const target = new EventTarget();
    self.addEventListener = target.addEventListener.bind(target);
    self.removeEventListener = target.removeEventListener.bind(target);
    self.dispatchEvent = target.dispatchEvent.bind(target);
    let messageHandler = null, messageErrorHandler = null, errorHandler = null;
    Object.defineProperties(self, {
        onmessage: { configurable: true, enumerable: true, get: () => messageHandler, set: value => { messageHandler = typeof value === 'function' ? value : null; } },
        onmessageerror: { configurable: true, enumerable: true, get: () => messageErrorHandler, set: value => { messageErrorHandler = typeof value === 'function' ? value : null; } },
        onerror: { configurable: true, enumerable: true, get: () => errorHandler, set: value => { errorHandler = typeof value === 'function' ? value : null; } }
    });
    self.postMessage = (message, transfer = undefined) => {
        const transfers = __cloneTransferList(transfer);
        host('workerPostValue', message, transfers);
    };
    trustedTypesHooks.report = init => setTimeout(() => target.dispatchEvent(markTrusted(
        new SecurityPolicyViolationEvent('securitypolicyviolation', init))), 0);
    const origin = globalThis.__urlInternals.origin();
    Object.defineProperty(self, 'origin', { configurable: true, enumerable: true, get: () => origin });
    self.close = () => host('workerClose');
    self.importScripts = (...urls) => {
        const sources = JSON.parse(String(host('workerImportScripts', JSON.stringify(
            urls.map(url => String(trustedText('TrustedScriptURL', url, 'WorkerGlobalScope importScripts')))))));
        if (!Array.isArray(sources)) throw new DOMException(sources.message, sources.name);
        for (const source of sources) host('runWorkerScript', source.code, source.url);
    };
    self.__dispatchWorkerMessage = serialized => {
        try {
            const {data, ports} = decodeMessage(String(serialized));
            const event = markTrusted(new MessageEvent('message', {data, ports}));
            target.dispatchEvent(event); messageHandler?.call(self, event);
        } catch (_) {
            const event = markTrusted(new MessageEvent('messageerror'));
            target.dispatchEvent(event); messageErrorHandler?.call(self, event);
        }
    };
})();
