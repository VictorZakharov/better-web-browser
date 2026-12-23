// Canvas helpers share a lexical scope in both Window and Worker. The DOM canvas
// class is private here: workers expose OffscreenCanvas, never HTMLElement.
(() => {
    'use strict';
    const host = __hostCall;
    const queueWebGlContextTask = globalThis.__webGlContextTask;
    delete globalThis.__webGlContextTask;
    const queueWebGpuTask = globalThis.__webGpuTask;
    delete globalThis.__webGpuTask;
    const markTrusted = globalThis.__markTrustedEvent;
    class HTMLElement {}
