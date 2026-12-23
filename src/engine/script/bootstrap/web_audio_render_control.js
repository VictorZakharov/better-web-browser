    let audioRenderPollScheduled = false;
    const audioRenderRetire = retired => {
        const context = liveAudioContext;
        if (!context) return;
        const state = audioContextState.get(context);
        // The report describes an earlier quantum. A gain or filter an author
        // has since given a new source is in use again and must not be dropped.
        const retiring = new Set();
        for (const [id] of retired) {
            const reference = audioRenderObjects.get(id);
            const node = reference && derefAudioSource(reference);
            if (node) retiring.add(node);
        }
        const reused = node => audioNodeState.get(node).inputs.some(port => [...port].some(edge =>
            activeAudioInput(state, edge) && !retiring.has(edge.source)));
        for (let settled = false; !settled;) {
            settled = true;
            for (const node of retiring) if (reused(node)) {
                retiring.delete(node);
                settled = false;
            }
        }
        for (const [id, ended] of retired) {
            const reference = audioRenderObjects.get(id);
            const node = reference && derefAudioSource(reference);
            if (!node) { audioRenderObjects.delete(id); continue; }
            if (ended) {
                const source = audioScheduledState.get(node);
                if (!source.ended) {
                    source.ended = true;
                    if (node instanceof AudioBufferSourceNode) releaseBufferSourceContent(node);
                    audioTask(() => node.dispatchEvent(new AudioEvent('ended')));
                }
            }
            if (!retiring.has(node)) continue;
            // Tail completion is decided by the rendering realm's actual DSP,
            // not the control realm's untouched filter/delay buffers.
            deactivateAudioVoiceNode(state, node);
            audioRenderObjects.delete(id);
        }
    };
    const pollAudioRender = () => {
        audioRenderPollScheduled = false;
        const context = liveAudioContext;
        if (!context) return;
        const live = audioContextState.get(context).live;
        const reply = audioHost('audioRenderPoll');
        if (reply) {
            const status = audioRenderParse(reply[0]);
            live.renderFrame = status.frame;
            for (const packet of status.packets) {
                audioRenderRetire(packet.retired);
                deliverAudioRenderCallbacks(context, packet.events, reply.slice(1), packet.arrayOffset);
            }
            if (status.error && live.phase === 'active') {
                console.error('Web Audio rendering stopped: ' + status.error);
                live.userSuspended = true;
                live.finalClose = true;
                settleLivePromises(live.resumePromises,
                    new AudioDOMException(status.error, 'NotSupportedError'));
                stopLiveStream(context);
            } else if (status.started && live.phase === 'active') {
                setAudioContextState(context, 'running');
                settleLivePromises(live.resumePromises);
            }
        }
        if (live.phase !== 'idle' && !audioRenderPollScheduled) {
            audioRenderPollScheduled = true;
            audioTask(pollAudioRender, 10);
        }
    };
    const startAudioRender = context => {
        const live = audioContextState.get(context).live;
        if (!audioHost('audioRenderStart', live.streamId, context.sampleRate))
            throw new AudioDOMException('Audio rendering thread could not start', 'NotSupportedError');
        flushAudioRender();
        if (!audioRenderPollScheduled) {
            audioRenderPollScheduled = true;
            audioTask(pollAudioRender, 0);
        }
    };
    const flushAudioRender = () => {
        if (audioRenderThread || !liveAudioContext) return;
        const live = audioContextState.get(liveAudioContext).live;
        if (!live.threaded || live.phase !== 'active') return;
        const changes = audioRenderChanges(liveAudioContext);
        if (!changes) return;
        if (changes.serialized && !audioHost('audioRenderGraph', changes.serialized))
            throw new AudioDOMException('Audio graph transfer exceeds the rendering limit', 'NotSupportedError');
        changes.commit();
    };
    Object.defineProperty(globalThis, '__flushAudioRender', {
        configurable: true, value: flushAudioRender
    });
