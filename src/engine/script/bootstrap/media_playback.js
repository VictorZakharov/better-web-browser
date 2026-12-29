    // A stream can change its picture size, for example when a player changes the quality.
    // https://html.spec.whatwg.org/multipage/media.html#concept-video-intrinsic-width
    const updateVideoSize = (element, input) => {
        const state = mediaStateFor(element), width = Number(input.width), height = Number(input.height);
        if (!state.videoWidth || !width || !height
            || (width === state.videoWidth && height === state.videoHeight)) return;
        state.videoWidth = width;
        state.videoHeight = height;
        queueMediaEvent(element, 'resize');
    };

    // Playback state that script sees while the decoder's answers are on their way.
    const updateMediaCanPlay = element => {
        const state = mediaStateFor(element);
        if (state.readyState < HTMLMediaElement.HAVE_CURRENT_DATA || waitsForMediaData(element)) return;
        let next = HTMLMediaElement.HAVE_CURRENT_DATA;
        for (let index = 0; index < state.buffered.length; index++) {
            if (state.buffered.start(index) <= state.currentTime
                && state.buffered.end(index) > state.currentTime) {
                // MSE SourceBuffer Monitoring permits a UA buffering threshold. Use three
                // seconds of contiguous active-track data, or the complete remaining resource.
                // https://www.w3.org/TR/media-source-2/#sourcebuffer-monitoring
                const end = state.buffered.end(index);
                next = end - state.currentTime >= 3 || end >= state.duration
                    ? HTMLMediaElement.HAVE_ENOUGH_DATA : HTMLMediaElement.HAVE_FUTURE_DATA;
                break;
            }
        }
        const previous = state.readyState;
        state.readyState = next;
        if (previous < HTMLMediaElement.HAVE_FUTURE_DATA && next >= HTMLMediaElement.HAVE_FUTURE_DATA)
            queueMediaEvent(element, 'canplay');
        if (previous < HTMLMediaElement.HAVE_ENOUGH_DATA && next === HTMLMediaElement.HAVE_ENOUGH_DATA)
            queueMediaEvent(element, 'canplaythrough');
    };

    const announcePlay = element => {
        const state = mediaStateFor(element);
        if (state.playEventDue) queueMediaEvent(element, 'play');
        state.playEventDue = false;
    };
    // A refused `play()` leaves the element paused, so that a click on it plays.
    // https://html.spec.whatwg.org/multipage/media.html#dom-media-play
    const refusePlay = element => {
        const state = mediaStateFor(element);
        if (!state.paused && !state.playEventDue) queueMediaEvent(element, 'pause');
        state.paused = true;
        state.playEventDue = false;
    };
    const rejectPendingPlayback = element => {
        mediaSourceForElement.get(element)?.__cancelPlayback();
        for (const [id, request] of pendingMediaRequests) {
            if (request.element !== element || !request.resolve) continue;
            pendingMediaRequests.delete(id);
            request.reject(new DOMException('Playback was interrupted by pause()', 'AbortError'));
        }
    };
    // Only a new rate is announced. Players set the rate again from their `ratechange` handler.
    // https://html.spec.whatwg.org/multipage/media.html#event-media-ratechange
    const setMediaRate = (element, name, value) => {
        const state = mediaStateFor(element);
        if (state[name] === value) return;
        state[name] = value;
        queueMediaEvent(element, 'ratechange');
    };
