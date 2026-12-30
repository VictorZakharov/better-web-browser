    // Media state changes only after the renderer acknowledges work by the contained media worker.
    const timeRangesConstructionToken = {};
    class TimeRanges {
        constructor(token, ranges = []) {
            if (token !== timeRangesConstructionToken) throw new TypeError('Illegal constructor');
            this.__ranges = ranges;
        }
        get length() { return this.__ranges.length; }
        start(index) { return this.__range(index)[0]; }
        end(index) { return this.__range(index)[1]; }
        __range(index) {
            index = Number(index);
            if (!Number.isInteger(index) || index < 0 || index >= this.__ranges.length)
                throw new DOMException('The index is not in the allowed range', 'IndexSizeError');
            return this.__ranges[index];
        }
    }
    const emptyTimeRanges = () => new TimeRanges(timeRangesConstructionToken);

    class MediaError {
        constructor(code, message = '') {
            this.code = Number(code) || 0;
            this.message = String(message);
        }
    }
    for (const [name, value] of Object.entries({
        MEDIA_ERR_ABORTED: 1,
        MEDIA_ERR_NETWORK: 2,
        MEDIA_ERR_DECODE: 3,
        MEDIA_ERR_SRC_NOT_SUPPORTED: 4
    })) {
        Object.defineProperty(MediaError, name, { enumerable: true, value });
        Object.defineProperty(MediaError.prototype, name, { enumerable: true, value });
    }

    const mediaStates = new WeakMap();
    let nextMediaRequest = 1;
    const pendingMediaRequests = new Map();
    const configureVolume = (element, state) => {
        if (state.srcObject) globalThis.__playCaptureStream?.(element);
        else mediaCommand(element, 0, 'configure', effectiveVolumeMillis(state));
    };
    const effectiveVolumeMillis = state => state.muted || state.audioTrackEnabled === false
        ? 0 : Math.round(state.volume * 1000);
    const mediaCommand = (element, requestId, command, ...args) => {
        const pending = pendingMediaRequests.get(requestId);
        if (pending) pending.element = element;
        traceMediaLifecycle(element, 'request:' + command);
        return host('mediaRequest', nodeId(element), requestId || nextMediaRequest++, command, ...args);
    };
    const mediaStateFor = element => {
        let state = mediaStates.get(element);
        if (!state) {
            state = {
                networkState: 0,
                readyState: 0,
                error: null,
                currentSrc: '',
                duration: NaN,
                currentTime: 0,
                defaultPlaybackRate: 1,
                playbackRate: 1,
                volume: 1,
                audioTrackEnabled: true,
                muted: element.hasAttribute('muted'),
                paused: true,
                ended: false,
                seeking: false,
                preservesPitch: true,
                srcObject: null,
                awaitingSourceReset: 0,
                buffered: emptyTimeRanges(),
                seekable: emptyTimeRanges(),
                played: emptyTimeRanges(),
                videoWidth: 0,
                videoHeight: 0
            };
            mediaStates.set(element, state);
        }
        return state;
    };
    const reflectBoolean = (prototype, property, attribute = property.toLowerCase()) =>
        Object.defineProperty(prototype, property, {
            configurable: true, enumerable: true,
            get() { return this.hasAttribute(attribute); },
            set(value) { this.toggleAttribute(attribute, !!value); }
        });
    const reflectString = (prototype, property, attribute = property.toLowerCase()) =>
        Object.defineProperty(prototype, property, {
            configurable: true, enumerable: true,
            get() { return this.getAttribute(attribute) || ''; },
            set(value) { this.setAttribute(attribute, value); }
        });

    class HTMLMediaElement extends HTMLElement {
        constructor(id, ...metadata) {
            if (id === undefined) throw new TypeError('Illegal constructor');
            super(id, ...metadata);
            mediaElementBrands.add(this);
            mediaStateFor(this);
        }
        get error() { return mediaStateFor(this).error; }
        get networkState() { return mediaStateFor(this).networkState; }
        get readyState() { return mediaStateFor(this).readyState; }
        get currentSrc() { return mediaStateFor(this).currentSrc; }
        get duration() { return mediaStateFor(this).duration; }
        get paused() { return mediaStateFor(this).paused; }
        get ended() { return mediaStateFor(this).ended; }
        get seeking() { return mediaStateFor(this).seeking; }
        get buffered() { return mediaStateFor(this).buffered; }
        get seekable() { return mediaStateFor(this).seekable; }
        get played() { return mediaStateFor(this).played; }
        get currentTime() { return mediaStateFor(this).currentTime; }
        set currentTime(value) {
            value = Number(value);
            if (!Number.isFinite(value)) throw new TypeError('currentTime must be finite');
            const state = mediaStateFor(this);
            value = Math.max(0, Number.isFinite(state.duration) ? Math.min(value, state.duration) : value);
            if (state.readyState === HTMLMediaElement.HAVE_NOTHING) {
                state.currentTime = value;
                updateTextTracks(this);
                return;
            }
            state.seeking = true;
            state.currentTime = value;
            updateTextTracks(this);
            queueMediaEvent(this, 'seeking');
            if (!beginMediaSourceSeek(this)) mediaCommand(this, 0, 'seek', value);
        }
        get defaultPlaybackRate() { return mediaStateFor(this).defaultPlaybackRate; }
        set defaultPlaybackRate(value) {
            value = Number(value);
            if (!Number.isFinite(value) || value === 0)
                throw new DOMException('Unsupported playback rate', 'NotSupportedError');
            setMediaRate(this, 'defaultPlaybackRate', value);
        }
        get playbackRate() { return mediaStateFor(this).playbackRate; }
        set playbackRate(value) {
            value = Number(value);
            if (!Number.isFinite(value) || value === 0)
                throw new DOMException('Unsupported playback rate', 'NotSupportedError');
            setMediaRate(this, 'playbackRate', value);
        }
        get volume() { return mediaStateFor(this).volume; }
        set volume(value) {
            value = Number(value);
            if (!Number.isFinite(value) || value < 0 || value > 1)
                throw new DOMException('Volume must be between zero and one', 'IndexSizeError');
            const state = mediaStateFor(this);
            if (state.volume === value) return;
            state.volume = value;
            this.dispatchEvent(new Event('volumechange'));
            configureVolume(this, state);
        }
        get muted() { return mediaStateFor(this).muted; }
        set muted(value) {
            const state = mediaStateFor(this);
            value = !!value;
            if (state.muted === value) return;
            state.muted = value;
            this.dispatchEvent(new Event('volumechange'));
            configureVolume(this, state);
        }
        get preservesPitch() { return mediaStateFor(this).preservesPitch; }
        set preservesPitch(value) { mediaStateFor(this).preservesPitch = !!value; }
        get mediaKeys() { return null; }
        setMediaKeys() {
            return Promise.reject(new DOMException(
                'Encrypted media playback is not supported',
                'NotSupportedError'
            ));
        }
        get srcObject() { return mediaStateFor(this).srcObject; }
        set srcObject(value) {
            if (value !== null && !globalThis.__isCaptureStream?.(value))
                throw new TypeError('Unsupported media source object');
            const state = mediaStateFor(this);
            const previousSource = state.srcObject;
            if (previousSource) globalThis.__detachCaptureStream?.(this, nodeId(this));
            state.srcObject = value;
            const resetRequestId = resetMediaElement(this);
            if (previousSource && !value) state.awaitingSourceReset = resetRequestId;
            if (value) selectMediaSource(this);
            else {
                const generation = mediaLoadGeneration.get(this);
                queueMediaTask(() => {
                    if (mediaLoadGeneration.get(this) === generation) restartMediaLoad(this);
                });
            }
        }
        load() {
            const state = mediaStateFor(this);
            traceMediaCallsite(this);
            if (state.srcObject) globalThis.__detachCaptureStream?.(this, nodeId(this));
            resetMediaElement(this);
            if (state.srcObject) {
                selectMediaSource(this);
                return;
            }
            const generation = mediaLoadGeneration.get(this);
            queueMediaTask(() => {
                if (mediaLoadGeneration.get(this) === generation) restartMediaLoad(this);
            });
        }
        play() {
            if (mediaStateFor(this).srcObject) {
                const state = mediaStateFor(this);
                if (!state.paused) return Promise.resolve();
                state.paused = false;
                globalThis.__playCaptureStream?.(this);
                this.dispatchEvent(markTrusted(new Event('play')));
                if (state.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA)
                    this.dispatchEvent(markTrusted(new Event('playing')));
                return Promise.resolve();
            }
            if (!host('mediaPlaybackSupported'))
                return Promise.reject(new DOMException('Embedded media playback is not supported yet', 'NotSupportedError'));
            const state = mediaStateFor(this);
            if (state.error) return Promise.reject(new DOMException(
                'The media resource cannot be played', 'NotSupportedError'));
            // HTML restarts a completed resource before resuming playback. Keep the seek
            // ahead of the playback command so the worker can repaint the first frame.
            if (state.ended && !mediaSourceForElement.has(this)) this.currentTime = 0;
            state.pausedByScript = false;
            if (state.paused) {
                // `play()` clears `paused` at once. The event waits until playing is allowed.
                state.paused = false;
                state.playEventDue = true;
            }
            const requestId = nextMediaRequest++;
            return new Promise((resolve, reject) => {
                const pending = { element: this, resolve, reject };
                pendingMediaRequests.set(requestId, pending);
                const volumeMillis = effectiveVolumeMillis(state);
                if (prepareMediaSourcePlayback(this, requestId, volumeMillis)) return;
                if (state.readyState === HTMLMediaElement.HAVE_NOTHING
                    && hasOrdinaryMediaSource(this)) {
                    pending.deferredOrdinaryPlayback = true;
                    beginOrdinaryMediaLoad(this);
                    return;
                }
                mediaCommand(this, requestId, 'playback', true, volumeMillis);
            });
        }
        pause() {
            const state = mediaStateFor(this);
            if (state.srcObject) {
                if (!state.paused) {
                    state.paused = true;
                    globalThis.__playCaptureStream?.(this);
                    this.dispatchEvent(markTrusted(new Event('pause')));
                }
                return;
            }
            rejectSeekingPlayback(this);
            rejectDeferredMediaPlayback(this,
                new DOMException('Playback was interrupted by pause()', 'AbortError'));
            rejectPendingPlayback(this);
            state.pausedByScript = true;
            if (!state.paused) {
                state.paused = true;
                announcePlay(this);
                queueMediaEvent(this, 'pause');
            }
            const requestId = nextMediaRequest++;
            pendingMediaRequests.set(requestId, { scriptPause: true });
            mediaCommand(this, requestId, 'playback', false, effectiveVolumeMillis(state));
        }
        fastSeek(time) { this.currentTime = time; }
        canPlayType(type) {
            if (!mediaElementBrands.has(this)) throw new TypeError('Invalid HTMLMediaElement receiver');
            if (!arguments.length) throw new TypeError('canPlayType requires a media type');
            return supportedMediaType(type);
        }
        getStartDate() { return new Date(NaN); }
    }
    installEventHandlerAttributes(HTMLMediaElement.prototype);
    for (const [name, value] of Object.entries({
        NETWORK_EMPTY: 0,
        NETWORK_IDLE: 1,
        NETWORK_LOADING: 2,
        NETWORK_NO_SOURCE: 3,
        HAVE_NOTHING: 0,
        HAVE_METADATA: 1,
        HAVE_CURRENT_DATA: 2,
        HAVE_FUTURE_DATA: 3,
        HAVE_ENOUGH_DATA: 4
    })) {
        Object.defineProperty(HTMLMediaElement, name, { enumerable: true, value });
        Object.defineProperty(HTMLMediaElement.prototype, name, { enumerable: true, value });
    }
    reflectBoolean(HTMLMediaElement.prototype, 'autoplay');
    reflectBoolean(HTMLMediaElement.prototype, 'controls');
    reflectBoolean(HTMLMediaElement.prototype, 'loop');
    reflectBoolean(HTMLMediaElement.prototype, 'defaultMuted', 'muted');
    reflectBoolean(HTMLMediaElement.prototype, 'disableRemotePlayback', 'disableremoteplayback');
    reflectString(HTMLMediaElement.prototype, 'preload');
    Object.defineProperty(HTMLMediaElement.prototype, 'crossOrigin', {
        configurable: true, enumerable: true,
        get() { return this.hasAttribute('crossorigin') ? this.getAttribute('crossorigin') : null; },
        set(value) {
            if (value == null) this.removeAttribute('crossorigin');
            else this.setAttribute('crossorigin', value);
        }
    });

    class HTMLVideoElement extends HTMLMediaElement {
        constructor(...args) { super(...args); videoElementBrands.add(this); }
        get videoWidth() { return mediaStateFor(this).videoWidth; }
        get videoHeight() { return mediaStateFor(this).videoHeight; }
    }
    reflectString(HTMLVideoElement.prototype, 'poster');
    reflectBoolean(HTMLVideoElement.prototype, 'playsInline', 'playsinline');

    class HTMLAudioElement extends HTMLMediaElement {}

    reflectString(HTMLSourceElement.prototype, 'type');

    // The clock moves on every turn of the page, which can be hundreds of times a second. Players
    // redraw their controls on this event, so like other browsers it goes out four times a second.
    // https://html.spec.whatwg.org/multipage/media.html#time-marches-on
    const timeUpdateIsDue = state => {
        const moved = Math.abs(state.currentTime - (state.timeUpdatedAt ?? -Infinity));
        if (moved < 0.25 * Math.min(1, Math.abs(state.playbackRate) || 1)) return false;
        state.timeUpdatedAt = state.currentTime;
        return true;
    };

    const applyMediaResponse = input => {
        const element = wrap(Number(input.target) || 0);
        if (!(element instanceof HTMLMediaElement)) return false;
        const state = mediaStateFor(element);
        const requestId = Number(input.requestId) || 0;
        // A prior decoder can complete before its queued reset. Its unsolicited
        // loaded/clock replies have no resource ID, so wait for reset's acknowledgement.
        if (state.awaitingSourceReset) {
            if (input.disposition === 'reset' && requestId === state.awaitingSourceReset)
                state.awaitingSourceReset = 0;
            else return true;
        }
        if (state.srcObject) return true;
        if (input.disposition !== 'time')
            traceMediaLifecycle(element, 'response:' + input.disposition,
                input.currentTime, input.duration);
        if (requestId && requestId < (state.requestFloor || 0)) {
            pendingMediaRequests.delete(requestId);
            return true;
        }
        if (state.readyState === HTMLMediaElement.HAVE_NOTHING
            && (input.disposition === 'time' || input.disposition === 'ended')) return true;
        const pending = requestId ? pendingMediaRequests.get(requestId) : null;
        if (requestId) pendingMediaRequests.delete(requestId);
        // Script may have paused or played again since it sent the command that is answered here.
        if (pending?.scriptPause && ['paused', 'denied'].includes(input.disposition)) return true;
        if (input.disposition === 'playing' && (requestId ? !pending : state.pausedByScript)) return true;
        updateVideoSize(element, input);
        if (applyMediaSeekResponse(element, input, pending)) return true;
        if ((input.disposition === 'time' || input.disposition === 'ended')
            && monitorMediaSourcePlayback(element, input.currentTime)) return true;
        switch (input.disposition) {
            case 'loaded':
                state.currentTime = Math.max(0, Number(input.currentTime) || 0);
                updateTextTracks(element);
                state.networkState = HTMLMediaElement.NETWORK_IDLE;
                state.readyState = HTMLMediaElement.HAVE_CURRENT_DATA;
                state.currentSrc = state.currentSrc || element.src;
                state.duration = Number(input.duration);
                state.videoWidth = Number(input.width) || 0;
                state.videoHeight = Number(input.height) || 0;
                // The worker reports separate buffered extents. A video-only MP4 has no
                // decoded audio stream and must not fabricate an AudioTrack merely because
                // its media clock can now advance without XAudio2.
                if (!input.buffered || Number(input.buffered[1]?.[1]) > 0)
                    exposeDecodedAudioTrack(element);
                if (state.videoWidth && state.videoHeight) exposeDecodedVideoTrack(element);
                state.buffered = new TimeRanges(timeRangesConstructionToken, [[0, state.duration]]);
                state.seekable = new TimeRanges(timeRangesConstructionToken, [[0, state.duration]]);
                notifyMediaSourceLoaded(element, state.duration, input.buffered);
                if (!mediaSourceForElement.has(element))
                    element.dispatchEvent(markTrusted(new Event('durationchange')));
                element.dispatchEvent(markTrusted(new Event('loadedmetadata')));
                element.dispatchEvent(markTrusted(new Event('loadeddata')));
                updateMediaCanPlay(element);
                const resumedPendingPlay = startDeferredMediaPlayback(element);
                if (element.autoplay && !resumedPendingPlay) element.play().catch(() => {});
                return true;
            case 'playing':
                if (state.paused) state.playEventDue = true;
                state.paused = false;
                state.ended = false;
                pending?.resolve();
                if (state.playEventDue) element.dispatchEvent(markTrusted(new Event('play')));
                state.playEventDue = false;
                element.dispatchEvent(markTrusted(new Event('playing')));
                return true;
            case 'paused':
                if (!state.paused) {
                    state.paused = true;
                    element.dispatchEvent(markTrusted(new Event('pause')));
                }
                return true;
            case 'time':
                traceMediaClock(element, input);
                state.currentTime = Math.max(0, Number(input.currentTime) || 0);
                updateTextTracks(element);
                updateMediaCanPlay(element);
                state.played = new TimeRanges(timeRangesConstructionToken, [[0, state.currentTime]]);
                if (timeUpdateIsDue(state))
                    element.dispatchEvent(markTrusted(new Event('timeupdate')));
                return true;
            case 'seeked':
                state.currentTime = Math.max(0, Number(input.currentTime) || 0);
                updateTextTracks(element);
                state.seeking = false;
                state.timeUpdatedAt = state.currentTime;
                element.dispatchEvent(markTrusted(new Event('timeupdate')));
                element.dispatchEvent(markTrusted(new Event('seeked')));
                return true;
            case 'configured':
            case 'reset':
            case 'committed':
                return true;
            case 'appended':
                state.duration = Math.max(Number(state.duration) || 0, Number(input.duration) || 0);
                state.buffered = new TimeRanges(timeRangesConstructionToken, [[0, state.duration]]);
                state.seekable = new TimeRanges(timeRangesConstructionToken, [[0, state.duration]]);
                notifyMediaSourceAppended(element, Number(input.duration), input.buffered);
                updateMediaCanPlay(element);
                element.dispatchEvent(markTrusted(new Event('progress')));
                return true;
            case 'media-error':
                pending?.reject?.(new DOMException('Media decode failed', 'NotSupportedError'));
                rejectDeferredMediaPlayback(element,
                    new DOMException('Media loading failed', 'NotSupportedError'));
                notifyMediaSourceError(element);
                if (!state.error) {
                    state.error = new MediaError(MediaError.MEDIA_ERR_DECODE, 'Media decode failed');
                    state.networkState = HTMLMediaElement.NETWORK_IDLE;
                    queueMediaEvent(element, 'error');
                }
                return false;
            case 'not-allowed':
                refusePlay(element);
                pending?.reject?.(new DOMException('Audible playback requires user activation', 'NotAllowedError'));
                return false;
            case 'ended':
                if (waitForMediaSourceData(element, input.currentTime)) return true;
                state.currentTime = Number.isFinite(state.duration) ? state.duration : state.currentTime;
                updateTextTracks(element);
                state.paused = true;
                state.ended = true;
                element.dispatchEvent(markTrusted(new Event('timeupdate')));
                element.dispatchEvent(markTrusted(new Event('ended')));
                return true;
            default:
                if (pending?.resolve) refusePlay(element);
                pending?.reject?.(new DOMException('Media playback is unavailable', 'NotSupportedError'));
                return false;
        }
    };

    globalThis.__receiveCapturedMediaFrame = (element, frame) => {
        if (!(element instanceof HTMLMediaElement) || !mediaStateFor(element).srcObject) return;
        const state = mediaStateFor(element);
        if (frame === null) {
            // The selected MediaStream lost its last live video track. Audio may
            // continue, so clear only the video dimensions, not the resource.
            state.videoWidth = state.videoHeight = 0;
            return;
        }
        const first = state.readyState === HTMLMediaElement.HAVE_NOTHING;
        state.videoWidth = Number(frame.width) || 0;
        state.videoHeight = Number(frame.height) || 0;
        state.currentTime = Math.max(0, Number(frame.time) || 0);
        state.readyState = HTMLMediaElement.HAVE_ENOUGH_DATA;
        if (first) {
            element.dispatchEvent(markTrusted(new Event('durationchange')));
            element.dispatchEvent(markTrusted(new Event('loadedmetadata')));
            element.dispatchEvent(markTrusted(new Event('loadeddata')));
            element.dispatchEvent(markTrusted(new Event('canplay')));
            element.dispatchEvent(markTrusted(new Event('canplaythrough')));
            if (!state.paused) element.dispatchEvent(markTrusted(new Event('playing')));
            else if (element.autoplay) element.play();
        }
        element.dispatchEvent(markTrusted(new Event('timeupdate')));
    };
