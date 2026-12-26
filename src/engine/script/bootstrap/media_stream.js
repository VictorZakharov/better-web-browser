// MediaStream and MediaStreamTrack. A track belongs to a source: a device or screen that the
// browser captures, or a remote peer. The source delivers its frames and is told when it ends.
// https://w3c.github.io/mediacapture-main/#stream-api
(() => {
    'use strict';
    const native = globalThis.__hostCall;
    const trusted = globalThis.__markTrustedEvent;
    const token = Symbol('media stream track');
    const trackState = new WeakMap(), streamState = new WeakMap();
    // Tracks by the number under which the host delivers frames. A live track stays here, so
    // that it can still end after script drops it.
    const video = new Map(), audio = new Map(), watchers = new Set(), observers = new Set();
    const changed = object => {
        for (const stream of streamState.has(object) ? [object] : streamsOf(object)) syncAudio(stream);
        for (const observer of [...observers]) observer(object);
    };

    const identifier = () => {
        const bytes = crypto.getRandomValues(new Uint8Array(16));
        bytes[6] = bytes[6] & 15 | 64;
        bytes[8] = bytes[8] & 63 | 128;
        const hex = Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('');
        return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join('-');
    };

    // A track must not keep throwaway derived streams alive.
    const collectedStreams = new FinalizationRegistry(record => {
        for (const state of record.trackStates) state.streams.delete(record.reference);
    });
    const streamsOf = track => {
        const streams = [], references = trackState.get(track).streams;
        for (const reference of references) {
            const stream = reference.deref();
            if (stream) streams.push(stream);
            else references.delete(reference);
        }
        return streams;
    };
    const slot = (states, object) => {
        const state = states.get(object);
        if (!state) throw new TypeError('Illegal invocation');
        return state;
    };
    const handlers = (Interface, types) => {
        for (const type of types) {
            const callbacks = new WeakMap();
            Object.defineProperty(Interface.prototype, 'on' + type, {
                configurable: true, enumerable: true,
                get() { return callbacks.get(this) ?? null; },
                set(value) {
                    if (!callbacks.has(this))
                        this.addEventListener(type, event => callbacks.get(this)?.call(this, event));
                    callbacks.set(this, typeof value === 'function' ? value : null);
                }
            });
        }
    };

    // Points each video element of a stream at the source of its first live video track.
    const syncElements = stream => {
        const state = streamState.get(stream);
        const track = state.tracks.find(track => track.kind === 'video' && track.readyState === 'live');
        const id = track ? trackState.get(track).source.id : 0;
        for (const [node, binding] of state.elements) {
            if (!(binding.element instanceof HTMLVideoElement)) continue;
            if (id !== binding.id) {
                if (binding.id) native('mediaCaptureDetach', binding.id, node);
                if (id) native('mediaCaptureAttach', id, node);
                binding.id = id;
            }
            if (id) binding.hidden = false;
            else if (!binding.hidden) {
                binding.hidden = true;
                globalThis.__receiveCapturedMediaFrame?.(binding.element, null);
                // The last video track left this stream, but its audio remains selected.
                // Hide the old frame without resetting the element's resource.
                native('mediaRequest', node, 0, 'select-video', false);
            }
        }
    };
    // Tells the host which tracks each playing element lets hear, and how loud.
    const syncAudio = stream => {
        const { tracks, elements } = streamState.get(stream);
        const heard = JSON.stringify(tracks.filter(track => track.kind === 'audio' && track.enabled
            && track.readyState === 'live').map(track => trackState.get(track).source.id));
        for (const [node, binding] of elements) {
            const { element } = binding, playing = !element.paused && !element.muted && element.volume > 0;
            const sound = playing ? heard : '[]', next = sound + element.volume;
            if (binding.sound === next) continue;
            binding.sound = next;
            native('mediaStreamPlay', node, sound, element.volume);
        }
    };
    // An element without a picture follows the sound instead.
    const followAudio = (track, time) => {
        for (const stream of streamsOf(track))
            for (const binding of streamState.get(stream).elements.values()) {
                const { element } = binding;
                if (binding.id || element.readyState && time - binding.time < 0.25) continue;
                binding.time = time;
                globalThis.__receiveCapturedMediaFrame?.(element, {width: 0, height: 0, time});
            }
    };
    const activityChanged = stream => {
        const state = streamState.get(stream), active = stream.active;
        if (state.wasActive !== active)
            stream.dispatchEvent(trusted(new Event(active ? 'active' : 'inactive')));
        state.wasActive = active;
    };
    // `notify` is false when script stopped the track itself, which fires no event.
    const end = (track, notify) => {
        const state = trackState.get(track);
        if (state.ended) return;
        state.ended = true;
        (state.kind === 'video' ? video : audio).delete(state.source.id);
        if (notify) track.dispatchEvent(trusted(new Event('ended')));
        if (state.kind === 'audio') globalThis.__webAudioCaptureStopped?.(track);
        changed(track);
        for (const stream of streamsOf(track)) {
            syncElements(stream);
            activityChanged(stream);
        }
    };

    class MediaStreamTrack extends EventTarget {
        constructor(key, source, kind, options) {
            super();
            if (key !== token) throw new TypeError('Illegal constructor');
            trackState.set(this, {
                source, kind, id: options.id ?? identifier(), label: options.label ?? '',
                enabled: true, muted: options.muted ?? false, ended: false, contentHint: '',
                settings: options.settings ?? {}, streams: new Set()
            });
        }
        get kind() { return slot(trackState, this).kind; }
        get id() { return slot(trackState, this).id; }
        get label() { return slot(trackState, this).label; }
        get enabled() { return slot(trackState, this).enabled; }
        set enabled(value) {
            const state = slot(trackState, this);
            state.enabled = !!value;
            if (state.ended) return;
            if (state.kind === 'audio' && !state.enabled) globalThis.__webAudioCaptureStopped?.(this);
            state.source.enable(this, state.enabled);
            changed(this);
        }
        get muted() { return slot(trackState, this).muted; }
        get readyState() { return slot(trackState, this).ended ? 'ended' : 'live'; }
        get contentHint() { return slot(trackState, this).contentHint; }
        set contentHint(value) {
            const state = slot(trackState, this);
            const hints = state.kind === 'video' ? ['', 'motion', 'detail', 'text']
                : ['', 'speech', 'speech-recognition', 'music'];
            if (hints.includes(String(value))) state.contentHint = String(value);
        }
        getCapabilities() { slot(trackState, this); return {}; }
        getConstraints() { slot(trackState, this); return {}; }
        getSettings() {
            const state = slot(trackState, this);
            return state.kind === 'video'
                ? {width: state.width || 0, height: state.height || 0, ...state.settings} : {...state.settings};
        }
        applyConstraints(constraints = {}) {
            if (constraints && Object.keys(constraints).length)
                return Promise.reject(new DOMException('Capture constraints are not adjustable',
                    'OverconstrainedError'));
            return Promise.resolve();
        }
        clone() {
            throw new DOMException('Capture track cloning is not supported', 'NotSupportedError');
        }
        stop() {
            const state = slot(trackState, this);
            if (state.ended) return;
            // The caller must be able to retry a Stop that could not be queued, so the source
            // is told before the track changes.
            state.source.stop(this);
            end(this, false);
        }
    }

    class MediaStream extends EventTarget {
        constructor(tracks = []) {
            super();
            const id = tracks instanceof MediaStream || !tracks?.[token] ? identifier() : tracks[token];
            tracks = tracks instanceof MediaStream ? tracks.getTracks() : [...new Set(tracks)];
            if (!tracks.every(track => trackState.has(track)))
                throw new TypeError('MediaStream requires MediaStreamTrack objects');
            const reference = new WeakRef(this);
            const cleanup = {reference, trackStates: new Set(tracks.map(track => trackState.get(track)))};
            streamState.set(this, {id, tracks, elements: new Map(), reference, cleanup,
                wasActive: tracks.some(track => track.readyState === 'live')});
            collectedStreams.register(this, cleanup);
            for (const state of cleanup.trackStates) state.streams.add(reference);
        }
        get id() { return slot(streamState, this).id; }
        get active() { return slot(streamState, this).tracks.some(track => track.readyState === 'live'); }
        getTracks() { return [...slot(streamState, this).tracks]; }
        getAudioTracks() { return this.getTracks().filter(track => track.kind === 'audio'); }
        getVideoTracks() { return this.getTracks().filter(track => track.kind === 'video'); }
        getTrackById(id) { return this.getTracks().find(track => track.id === String(id)) || null; }
        addTrack(track) {
            if (!trackState.has(track)) throw new TypeError('Expected MediaStreamTrack');
            if (add(this, track)) activityChanged(this);
        }
        removeTrack(track) {
            if (!trackState.has(track)) throw new TypeError('Expected MediaStreamTrack');
            if (remove(this, track)) activityChanged(this);
        }
        clone() {
            throw new DOMException('Capture stream cloning is not supported', 'NotSupportedError');
        }
    }
    const add = (stream, track) => {
        const state = slot(streamState, stream), membership = trackState.get(track);
        if (state.tracks.includes(track)) return false;
        state.tracks.push(track);
        membership.streams.add(state.reference);
        state.cleanup.trackStates.add(membership);
        syncElements(stream);
        changed(stream);
        return true;
    };
    const remove = (stream, track) => {
        const state = slot(streamState, stream), membership = trackState.get(track);
        const index = state.tracks.indexOf(track);
        if (index < 0) return false;
        state.tracks.splice(index, 1);
        membership.streams.delete(state.reference);
        state.cleanup.trackStates.delete(membership);
        syncElements(stream);
        changed(stream);
        return true;
    };
    class MediaStreamTrackEvent extends Event {
        #track;
        constructor(type, options) {
            super(type, options);
            if (!trackState.has(options?.track))
                throw new TypeError('MediaStreamTrackEvent requires a track');
            this.#track = options.track;
        }
        get track() { return this.#track; }
    }
    handlers(MediaStreamTrack, ['ended', 'mute', 'unmute']);
    handlers(MediaStream, ['addtrack', 'removetrack', 'active', 'inactive']);
    for (const Interface of [MediaStream, MediaStreamTrack, MediaStreamTrackEvent]) {
        Object.defineProperty(Interface.prototype, Symbol.toStringTag, {value: Interface.name, configurable: true});
        Object.defineProperty(globalThis, Interface.name, {value: Interface, writable: true, configurable: true});
    }

    globalThis.__isCaptureStream = value => streamState.has(value);
    globalThis.__attachCaptureStream = (element, node) => {
        const state = streamState.get(element.srcObject);
        if (!state) return;
        if (!state.elements.has(node)) state.elements.set(node, {element, id: 0, hidden: false});
        syncElements(element.srcObject);
        syncAudio(element.srcObject);
    };
    globalThis.__playCaptureStream = element => syncAudio(element.srcObject);
    globalThis.__detachCaptureStream = (element, node) => {
        const state = streamState.get(element.srcObject), binding = state?.elements.get(node);
        if (!binding) return;
        state.elements.delete(node);
        if (binding.id) native('mediaCaptureDetach', binding.id, node);
        native('mediaStreamPlay', node, '[]', 0);
    };
    // What the sources of tracks use. The scripts that own a source take this and nobody else.
    Object.defineProperty(globalThis, '__mediaTracks', {configurable: true, value: {
        // `watchers` get every audio packet. `observers` hear when a stream gains or loses a
        // track, and when a track is enabled, disabled or ends, all of which fire no event.
        handlers, end, watchers, observers,
        create(source, kind, options = {}) {
            const track = new MediaStreamTrack(token, source, kind, options);
            (kind === 'video' ? video : audio).set(source.id, track);
            return track;
        },
        // A stream whose number of tracks and whose id come from a remote peer.
        stream: id => new MediaStream(Object.assign([], {[token]: id})),
        isTrack: value => trackState.has(value),
        sourceOf: track => trackState.get(track).source.id,
        // Changes that a peer made to a stream, which script hears about.
        add(stream, track) {
            if (!add(stream, track)) return;
            stream.dispatchEvent(trusted(new MediaStreamTrackEvent('addtrack', {track})));
            activityChanged(stream);
        },
        remove(stream, track) {
            if (!remove(stream, track)) return;
            stream.dispatchEvent(trusted(new MediaStreamTrackEvent('removetrack', {track})));
            activityChanged(stream);
        },
        mute(track, muted) {
            const state = trackState.get(track);
            if (state.muted === muted || state.ended) return;
            state.muted = muted;
            if (muted && state.kind === 'audio') globalThis.__webAudioCaptureStopped?.(track);
            track.dispatchEvent(trusted(new Event(muted ? 'mute' : 'unmute')));
        },
        find: (kind, id) => (kind === 'video' ? video : audio).get(id)
    }});
    globalThis.__receiveMediaCaptureFrame = payload => {
        const frame = JSON.parse(String(payload)), track = video.get(Number(frame.id));
        if (!track) return;
        const state = trackState.get(track);
        state.width = Number(frame.width) || 0;
        state.height = Number(frame.height) || 0;
        if (!state.enabled) return;
        for (const stream of streamsOf(track))
            for (const binding of streamState.get(stream).elements.values())
                if (binding.id === state.source.id)
                    globalThis.__receiveCapturedMediaFrame?.(binding.element, frame);
    };
    globalThis.__receiveMediaCaptureAudioFrame = (id, sequence, timestamp100ns,
        sampleRate, channels, frames, pcmBytes) => {
        const track = audio.get(Number(id));
        if (!track || !(pcmBytes instanceof Uint8Array)) return;
        const bytes = Number(frames) * Number(channels) * 2;
        if (pcmBytes.length !== bytes || bytes > 3840 || bytes <= 0) return;
        followAudio(track, Number(timestamp100ns) / 1e7);
        const samples = track.enabled ? pcmBytes : new Uint8Array(bytes);
        for (const watcher of watchers)
            watcher(track, sequence, timestamp100ns, sampleRate, channels, frames, samples);
        globalThis.__webAudioCaptureFrame?.(track, sequence, timestamp100ns,
            sampleRate, channels, frames, samples);
    };
})();
