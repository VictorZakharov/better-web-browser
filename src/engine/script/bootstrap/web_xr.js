// navigator.xr with sessions that draw inside the page. There is no headset support, and pages are
// told so: only 'inline' sessions are supported, as on any computer without a headset.
// https://immersive-web.github.io/webxr/
(() => {
    'use strict';
    const xr = globalThis.__xr;
    delete globalThis.__xr;
    const {handlers} = globalThis.__mediaTracks;
    const native = globalThis.__hostCall, trusted = globalThis.__markTrustedEvent;
    if (native('deviceContext') === 'none') {
        delete globalThis.XRRigidTransform;
        return;
    }
    const {IDENTITY, expose, fail, guard, invert, multiply, perspective, readers, rigid, slot, slots,
        token} = xr;
    const requestFrame = globalThis.requestAnimationFrame.bind(globalThis);
    const cancelFrame = globalThis.cancelAnimationFrame.bind(globalThis);
    const doc = document;
    const MODES = ['inline', 'immersive-vr', 'immersive-ar'];
    const SPACES = ['viewer', 'local', 'local-floor', 'bounded-floor', 'unbounded'];
    const dictionary = (value, name) => {
        if (value === undefined || value === null) return {};
        if (typeof value !== 'object' && typeof value !== 'function')
            throw new TypeError(`${name} must be a dictionary`);
        return value;
    };
    const choice = (value, allowed, name) => {
        value = String(value);
        if (!allowed.includes(value)) throw new TypeError(`'${value}' is not a valid ${name}`);
        return value;
    };
    const double = (value, name) => {
        value = Number(value);
        if (!Number.isFinite(value)) throw new TypeError(`${name} must be finite`);
        return value;
    };

    class XRSpace extends EventTarget {
        constructor(key) {
            super();
            guard(key);
        }
    }
    // Without a sensor the viewer rests at the origin, so every space differs from it by an offset
    // that the page chose.
    class XRReferenceSpace extends XRSpace {
        constructor(key, session, offset) {
            super(key);
            slots.set(this, {session, offset});
        }
        getOffsetReferenceSpace(originOffset) {
            if (!(originOffset instanceof XRRigidTransform))
                throw new TypeError('originOffset must be an XRRigidTransform');
            const {session, offset} = slot(this);
            return new XRReferenceSpace(token, session,
                multiply(offset, slot(originOffset).transform));
        }
    }
    handlers(XRReferenceSpace, ['reset']);

    class XRViewport {
        constructor(key, width, height) {
            guard(key);
            slots.set(this, {x: 0, y: 0, width, height});
        }
    }
    readers(XRViewport, ['x', 'y', 'width', 'height']);

    class XRView {
        constructor(key, frame, transform, projectionMatrix) {
            guard(key);
            slots.set(this, {frame, eye: 'none', projectionMatrix, transform,
                recommendedViewportScale: null});
        }
        // The page's own canvas already has the size that it should have.
        requestViewportScale(scale) {
            slot(this);
            if (scale !== null && scale !== undefined) double(scale, 'scale');
        }
    }
    readers(XRView, ['eye', 'projectionMatrix', 'transform', 'recommendedViewportScale']);

    class XRPose {
        constructor(key, transform) {
            guard(key);
            slots.set(this, {transform, emulatedPosition: true, linearVelocity: null,
                angularVelocity: null});
        }
    }
    readers(XRPose, ['transform', 'emulatedPosition', 'linearVelocity', 'angularVelocity']);
    class XRViewerPose extends XRPose {
        constructor(key, transform, views) {
            super(key, transform);
            slot(this).views = Object.freeze(views);
        }
    }
    readers(XRViewerPose, ['views']);

    class XRFrame {
        constructor(key, session, time) {
            guard(key);
            slots.set(this, {session, predictedDisplayTime: time, active: true, animation: true});
        }
        getViewerPose(referenceSpace) {
            const {session} = usable(this, referenceSpace);
            if (!slot(this).animation) fail('Only an animation frame has a viewer pose.');
            const transform = rigid(invert(slot(referenceSpace).offset));
            const {renderState} = slot(session);
            const {inlineVerticalFieldOfView, depthNear, depthFar} = slot(renderState);
            const {drawingBufferWidth, drawingBufferHeight} = slot(slot(renderState).baseLayer).context;
            const projection = perspective(inlineVerticalFieldOfView,
                Math.max(drawingBufferWidth, 1) / Math.max(drawingBufferHeight, 1), depthNear, depthFar);
            return new XRViewerPose(token, transform, [new XRView(token, this, transform, projection)]);
        }
        getPose(space, baseSpace) {
            usable(this, space);
            usable(this, baseSpace);
            return new XRPose(token,
                rigid(multiply(invert(slot(baseSpace).offset), slot(space).offset)));
        }
    }
    readers(XRFrame, ['session', 'predictedDisplayTime']);
    const usable = (frame, space) => {
        const state = slot(frame);
        if (!(space instanceof XRSpace)) throw new TypeError('An XRSpace is required');
        if (!state.active) fail('The frame is only valid during its callback.');
        if (slot(space).session !== state.session) fail('The space belongs to another session.');
        return state;
    };

    class XRLayer extends EventTarget {
        constructor() {
            super();
            if (new.target === XRLayer) throw new TypeError('Illegal constructor');
        }
    }
    class XRWebGLLayer extends XRLayer {
        constructor(session, context, init) {
            super();
            if (!(session instanceof XRSession)) throw new TypeError('session must be an XRSession');
            if (!(context instanceof WebGLRenderingContext || context instanceof WebGL2RenderingContext))
                throw new TypeError('context must be a WebGL context');
            dictionary(init, 'layerInit');
            if (slot(session).ended) fail('The session has ended.');
            if (context.isContextLost()) fail('The WebGL context is lost.');
            slots.set(this, {session, context, antialias: context.getContextAttributes().antialias,
                ignoreDepthValues: true, fixedFoveation: null, framebuffer: null});
        }
        // An inline session draws into the canvas itself.
        get framebufferWidth() { return slot(this).context.drawingBufferWidth; }
        get framebufferHeight() { return slot(this).context.drawingBufferHeight; }
        getViewport(view) {
            if (!(view instanceof XRView)) throw new TypeError('view must be an XRView');
            const {frame} = slot(view), {session, context} = slot(this);
            if (!slot(frame).active) fail('The view is only valid during the callback of its frame.');
            if (slot(frame).session !== session) fail('The view belongs to another session.');
            return new XRViewport(token, context.drawingBufferWidth, context.drawingBufferHeight);
        }
        static getNativeFramebufferScaleFactor(session) {
            if (!(session instanceof XRSession)) throw new TypeError('session must be an XRSession');
            return slot(session).ended ? 0 : 1;
        }
    }
    readers(XRWebGLLayer, ['antialias', 'ignoreDepthValues', 'fixedFoveation', 'framebuffer']);

    class XRRenderState {
        constructor(key, values) {
            guard(key);
            slots.set(this, values);
        }
    }
    readers(XRRenderState, ['depthNear', 'depthFar', 'inlineVerticalFieldOfView', 'baseLayer']);

    class XRInputSourceArray {
        constructor(key) {
            guard(key);
            slots.set(this, {});
        }
        get length() { return slot(this) && 0; }
        *[Symbol.iterator]() { slot(this); }
        *entries() { slot(this); }
        *keys() { slot(this); }
        *values() { slot(this); }
        forEach() { slot(this); }
    }

    class XRSession extends EventTarget {
        constructor(key, enabledFeatures) {
            super();
            guard(key);
            slots.set(this, {
                enabledFeatures: Object.freeze(enabledFeatures), ended: false, pending: null,
                callbacks: new Map(), running: null, last: 0, request: 0,
                inputSources: new XRInputSourceArray(token), environmentBlendMode: 'opaque',
                interactionMode: 'screen-space', frameRate: undefined,
                supportedFrameRates: undefined, isSystemKeyboardSupported: false,
                renderState: new XRRenderState(token, {depthNear: 0.1, depthFar: 1000,
                    inlineVerticalFieldOfView: Math.PI / 2, baseLayer: null})
            });
        }
        get visibilityState() {
            return !slot(this).ended && doc.visibilityState === 'visible' ? 'visible' : 'hidden';
        }
        updateRenderState(init) {
            const state = slot(this), changes = {};
            init = dictionary(init, 'state');
            if (state.ended) fail('The session has ended.');
            for (const name of ['depthNear', 'depthFar', 'inlineVerticalFieldOfView'])
                if (init[name] !== undefined && init[name] !== null) changes[name] = double(init[name], name);
            for (const name of ['depthNear', 'depthFar'])
                if (changes[name] < 0) changes[name] = 0;
            if (changes.inlineVerticalFieldOfView !== undefined)
                changes.inlineVerticalFieldOfView =
                    Math.min(Math.max(changes.inlineVerticalFieldOfView, 0.01), Math.PI - 0.01);
            if (init.layers !== undefined && init.layers !== null && [...init.layers].length)
                fail('Layers need a headset session.', 'NotSupportedError');
            if (init.baseLayer !== undefined) {
                if (init.baseLayer !== null) {
                    if (!(init.baseLayer instanceof XRWebGLLayer))
                        throw new TypeError('baseLayer must be an XRWebGLLayer');
                    if (slot(init.baseLayer).session !== this)
                        fail('The layer belongs to another session.');
                }
                changes.baseLayer = init.baseLayer;
            }
            // It takes effect with the next frame, so that no frame sees half of a change.
            if (Object.keys(changes).length)
                state.pending = {...(state.pending ?? slot(state.renderState)), ...changes};
            schedule(this);
        }
        async updateTargetFrameRate(rate) {
            double(rate, 'rate');
            fail('An inline session follows the page.');
        }
        async requestReferenceSpace(type) {
            type = choice(type, SPACES, 'XRReferenceSpaceType');
            const state = slot(this);
            if (state.ended) fail('The session has ended.');
            if (!state.enabledFeatures.includes(type))
                fail(`The '${type}' reference space is not available.`, 'NotSupportedError');
            return new XRReferenceSpace(token, this, IDENTITY);
        }
        requestAnimationFrame(callback) {
            if (typeof callback !== 'function') throw new TypeError('callback must be a function');
            const state = slot(this);
            if (state.ended) return 0;
            state.callbacks.set(++state.last, callback);
            schedule(this);
            return state.last;
        }
        cancelAnimationFrame(handle) {
            const state = slot(this);
            handle = Number(handle) >>> 0;
            state.callbacks.delete(handle);
            state.running?.delete(handle);
        }
        async end() {
            const state = slot(this);
            if (state.ended) fail('The session has already ended.');
            state.ended = true;
            state.callbacks.clear();
            state.running?.clear();
            cancelFrame(state.request);
            sessions.delete(this);
            this.dispatchEvent(trusted(new XRSessionEvent('end', {session: this})));
        }
    }
    readers(XRSession, ['renderState', 'inputSources', 'enabledFeatures', 'environmentBlendMode',
        'interactionMode', 'frameRate', 'supportedFrameRates', 'isSystemKeyboardSupported']);
    handlers(XRSession, ['end', 'inputsourceschange', 'select', 'selectstart', 'selectend', 'squeeze',
        'squeezestart', 'squeezeend', 'visibilitychange', 'frameratechange']);

    const sessions = new Set();
    // Frames come with those of the page. A session without a layer has nothing to draw into, so
    // its callbacks wait until it gets one.
    const schedule = session => {
        const state = slot(session);
        const layer = state.pending ? state.pending.baseLayer : slot(state.renderState).baseLayer;
        if (state.request || state.ended || (!state.pending && !(layer && state.callbacks.size))) return;
        state.request = requestFrame(time => {
            state.request = 0;
            if (state.pending) {
                state.renderState = new XRRenderState(token, state.pending);
                state.pending = null;
            }
            if (slot(state.renderState).baseLayer && state.callbacks.size) draw(session, state, time);
            if (!state.ended) schedule(session);
        });
    };
    const draw = (session, state, time) => {
        const frame = new XRFrame(token, session, time);
        const callbacks = state.running = state.callbacks;
        state.callbacks = new Map();
        for (const [handle, callback] of callbacks) {
            // One callback may cancel another of the same frame.
            if (!callbacks.has(handle)) continue;
            try { Reflect.apply(callback, undefined, [time, frame]); }
            catch (error) { globalThis.reportError(error); }
        }
        state.running = null;
        slot(frame).active = false;
    };
    doc.addEventListener('visibilitychange', () => {
        for (const session of [...sessions])
            session.dispatchEvent(trusted(new XRSessionEvent('visibilitychange', {session})));
    });

    class XRSessionEvent extends Event {
        constructor(type, init) {
            super(type, init);
            const {session} = dictionary(init, 'XRSessionEventInit');
            if (!(session instanceof XRSession)) throw new TypeError('session must be an XRSession');
            slots.set(this, {session});
        }
    }
    readers(XRSessionEvent, ['session']);
    class XRReferenceSpaceEvent extends Event {
        constructor(type, init) {
            super(type, init);
            const {referenceSpace, transform = null} = dictionary(init, 'XRReferenceSpaceEventInit');
            if (!(referenceSpace instanceof XRReferenceSpace))
                throw new TypeError('referenceSpace must be an XRReferenceSpace');
            if (transform !== null && !(transform instanceof XRRigidTransform))
                throw new TypeError('transform must be an XRRigidTransform');
            slots.set(this, {referenceSpace, transform});
        }
    }
    readers(XRReferenceSpaceEvent, ['referenceSpace', 'transform']);

    class XRSystem extends EventTarget {
        constructor(key) {
            super();
            guard(key);
            slots.set(this, {});
        }
        async isSessionSupported(mode) {
            slot(this);
            return choice(mode, MODES, 'XRSessionMode') === 'inline';
        }
        async requestSession(mode, options) {
            slot(this);
            mode = choice(mode, MODES, 'XRSessionMode');
            options = dictionary(options, 'options');
            const required = [...options.requiredFeatures ?? []].map(String);
            [...options.optionalFeatures ?? []].map(String);
            if (mode !== 'inline') fail('No headset is available.', 'NotSupportedError');
            // Everything but the viewer's own space needs a sensor.
            const missing = required.find(feature => feature !== 'viewer');
            if (missing !== undefined)
                fail(`The feature '${missing}' is not available.`, 'NotSupportedError');
            const session = new XRSession(token, ['viewer']);
            sessions.add(session);
            return session;
        }
    }
    handlers(XRSystem, ['devicechange']);

    // Any context can draw for an inline session, so there is never anything to change.
    for (const Interface of [WebGLRenderingContext, WebGL2RenderingContext])
        Object.defineProperty(Interface.prototype, 'makeXRCompatible', {
            configurable: true, enumerable: true, writable: true,
            value: async function makeXRCompatible() {
                if (this.isContextLost()) fail('The WebGL context is lost.');
            }
        });
    expose(XRFrame, XRInputSourceArray, XRLayer, XRPose, XRReferenceSpace, XRReferenceSpaceEvent,
        XRRenderState, XRSession, XRSessionEvent, XRSpace, XRSystem, XRView, XRViewerPose, XRViewport,
        XRWebGLLayer);
    const system = new XRSystem(token);
    Object.defineProperty(navigator, 'xr', {configurable: true, enumerable: true, get: () => system});
})();
