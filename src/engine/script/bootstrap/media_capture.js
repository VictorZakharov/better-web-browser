// Tracks of cameras, microphones and screens. A stream is created only after the browser has
// asked the user and started the capture. Device identity never enters this realm.
// https://w3c.github.io/mediacapture-main/#dom-mediadevices-getusermedia
// https://w3c.github.io/mediacapture-screen-share/#dom-mediadevices-getdisplaymedia
(() => {
    'use strict';
    const tracks = globalThis.__mediaTracks;
    if (!navigator.mediaDevices) {
        // The embedder captures this callback before author script even in an insecure realm.
        // Such a realm cannot request capture, so every delivery is a no-op.
        globalThis.__receiveMediaCaptureUpdate = () => {};
        return;
    }
    const native = globalThis.__hostCall;
    const pending = new Map(), active = new Map();
    // The numbers by which the host knows the two tracks of one capture.
    const VIDEO = 1, AUDIO = 2;
    const source = id => {
        const number = track => track.kind === 'video' ? VIDEO : AUDIO;
        return {
            id,
            enable: (track, enabled) => native('mediaCaptureEnable', id, number(track), enabled),
            stop: track => native('mediaCaptureStop', id, number(track))
        };
    };

    const normalizeConstraint = (value, kind) => {
        if (value === undefined || value === false) return false;
        if (value === true) return true;
        if (value === null || typeof value !== 'object')
            throw new TypeError(`${kind} must be a boolean or constraint set`);
        // The native backend currently selects the system default device. Reject mandatory
        // constraints it cannot check rather than silently returning a nonconforming track.
        for (const [name, setting] of Object.entries(value)) {
            // Advanced sets express ordered preferences, not requirements. Until the
            // backend can select among devices, none can improve on the default.
            if (name === 'advanced') continue;
            if (setting && typeof setting === 'object' &&
                ('exact' in setting || 'min' in setting || 'max' in setting)) {
                const error = new DOMException(`Unsupported mandatory ${name} constraint`,
                    'OverconstrainedError');
                Object.defineProperty(error, 'constraint', { value: name });
                throw error;
            }
        }
        return true;
    };
    // The user picks what to share, so a page may state preferences but not requirements.
    const checkDisplayConstraint = (value, kind) => {
        if (value === undefined || typeof value === 'boolean') return;
        if (value === null || typeof value !== 'object')
            throw new TypeError(`${kind} must be a boolean or constraint set`);
        for (const [name, setting] of Object.entries(value))
            if (name === 'advanced' || setting && typeof setting === 'object' &&
                ('exact' in setting || 'min' in setting))
                throw new TypeError(`getDisplayMedia does not accept a mandatory ${name} constraint`);
    };
    const request = (display, start) => new Promise((resolve, reject) => {
        try { pending.set(start(), { resolve, reject, display }); }
        catch (error) { reject(error); }
    });

    Object.defineProperties(MediaDevices.prototype, {
        getUserMedia: { configurable: true, enumerable: true, writable: true,
            value: function getUserMedia(constraints) {
                if (this !== navigator.mediaDevices)
                    return Promise.reject(new TypeError('Illegal invocation'));
                return request(false, () => {
                    if (!constraints || typeof constraints !== 'object')
                        throw new TypeError('getUserMedia requires a constraints object');
                    const microphone = normalizeConstraint(constraints.audio, 'audio');
                    const camera = normalizeConstraint(constraints.video, 'video');
                    if (!microphone && !camera)
                        throw new TypeError('At least one media track must be requested');
                    return Number(native('mediaCaptureStart', microphone, camera));
                });
            } },
        // Sound is never captured: the options allow a stream without it.
        getDisplayMedia: { configurable: true, enumerable: true, writable: true,
            value: function getDisplayMedia(options = {}) {
                if (this !== navigator.mediaDevices)
                    return Promise.reject(new TypeError('Illegal invocation'));
                return request(true, () => {
                    if (options === null) options = {};
                    if (typeof options !== 'object')
                        throw new TypeError('getDisplayMedia requires an options object');
                    if (options.video === false)
                        throw new TypeError('getDisplayMedia always captures video');
                    checkDisplayConstraint(options.video, 'video');
                    checkDisplayConstraint(options.audio, 'audio');
                    if (!native('mediaCaptureActivated'))
                        throw new DOMException('getDisplayMedia requires a user gesture', 'InvalidStateError');
                    return Number(native('mediaCaptureStartDisplay'));
                });
            } }
    });

    globalThis.__receiveMediaCaptureUpdate = payload => {
        const update = JSON.parse(String(payload)), id = Number(update.id);
        const waiting = pending.get(id);
        pending.delete(id);
        if (update.kind === 'started') {
            if (!waiting) return;
            const owner = source(id), started = [];
            if (update.microphone) started.push(tracks.create(owner, 'audio'));
            if (update.camera) started.push(tracks.create(owner, 'video',
                waiting.display ? { settings: { cursor: 'always' } } : {}));
            active.set(id, started);
            waiting.resolve(new MediaStream(started));
            return;
        }
        if (update.kind === 'error')
            waiting?.reject(new DOMException('Media capture failed', update.error));
        const live = active.get(id);
        if (!live) return;
        const kind = update.kind !== 'trackEnded' ? '' : update.trackId === VIDEO ? 'video' : 'audio';
        for (const track of live) if (!kind || track.kind === kind) tracks.end(track, true);
        if (live.every(track => track.readyState === 'ended')) active.delete(id);
    };
})();
