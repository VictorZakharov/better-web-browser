// Web Audio's offline and live renderers share this consecutively concatenated graph.
(() => {
    'use strict';
    // The Web Audio rendering quantum is fixed at 128 sample frames.
    const AUDIO_QUANTUM = 128;
    const MAX_AUDIO_BUFFER_BYTES = 256 * 1024 * 1024;
    // A fight in a game keeps several hundred short voices scheduled at once. The
    // rendering work limit below, not the node count, bounds the actual cost.
    const MAX_AUDIO_NODES = 1024;
    const MAX_AUDIO_CONNECTIONS = 2048;
    const MAX_AUDIO_DELAY_BYTES = 32 * 1024 * 1024;
    const MAX_AUDIO_SOURCE_SNAPSHOT_BYTES = 512 * 1024 * 1024;
    const MAX_AUDIO_AUTOMATION_CURVE_BYTES = 32 * 1024 * 1024;
    const audioWorkWithinLimit = (state, nodes) => {
        // Resolving every bus width costs as much as the graph is large, and
        // games edit the graph many times a frame. Without wide buses no node
        // costs more than two channels per port and connection, so a small
        // graph is within the limit whatever its shape.
        const bound = nodes * (state.channels + 2) + 2 * state.connections;
        const work = !state.wideBuses && !Number.isFinite(state.length) &&
            AUDIO_QUANTUM * bound <= 262_144 ? bound : audioGraphWork(state, nodes);
        return (!Number.isFinite(state.length) || state.length * work <= 64_000_000) &&
            AUDIO_QUANTUM * work <= 262_144;
    };
    const audioContextState = new WeakMap();
    // Counts control-side edits, so publishing to the rendering agent can skip
    // unchanged nodes instead of serializing the whole graph after every task.
    const touchAudioNode = node => {
        const state = audioNodeState.get(node);
        if (!state) return;
        state.edits++;
        audioContextState.get(node.context).edits++;
    };
    const audioTask = globalThis.__webAudioRenderTask;
    const audioHost = globalThis.__webAudioHostCall;
    delete globalThis.__webAudioRenderTask;
    delete globalThis.__webAudioHostCall;
    const AudioPromise = globalThis.Promise;
    const AudioEvent = globalThis.Event;
    const AudioDOMException = globalThis.DOMException;
    const trustAudioEvent = globalThis.__markTrustedEvent;

    const finite = (value, name) => {
        value = +value;
        if (!Number.isFinite(value)) throw new TypeError(name + ' must be finite');
        return value;
    };
    const finiteFloat = (value, name) => {
        const converted = Math.fround(finite(value, name));
        if (!Number.isFinite(converted))
            throw new TypeError(name + ' is outside the float range');
        return converted;
    };
    const positiveFloat = (value, name) => {
        value = finiteFloat(value, name);
        if (value <= 0) throw new RangeError(name + ' must be positive');
        return value;
    };
    const nonnegative = (value, name) => {
        value = finite(value, name);
        if (value < 0) throw new RangeError(name + ' must be nonnegative');
        return value;
    };
    const positive = (value, name) => {
        value = finite(value, name);
        if (value <= 0) throw new RangeError(name + ' must be positive');
        return value;
    };
    const validSampleRate = value => {
        value = positive(value, 'sampleRate');
        if (value < 8000 || value > 192000)
            throw new DOMException('Unsupported sample rate', 'NotSupportedError');
        return value;
    };
    const validChannels = value => {
        value = Number(value);
        if (!Number.isInteger(value) || value < 1 || value > 32)
            throw new DOMException('Unsupported channel count', 'NotSupportedError');
        return value;
    };
    const validLength = value => {
        value = Number(value);
        if (!Number.isInteger(value) || value < 1)
            throw new DOMException('Invalid buffer length', 'NotSupportedError');
        return value;
    };
    const silence = (channels, frames) =>
        Array.from({ length: channels }, () => new Float32Array(frames));
