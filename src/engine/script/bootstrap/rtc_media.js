// The senders, receivers and transceivers of a connection, and its transports.
// https://www.w3.org/TR/webrtc/#rtp-media-api
(() => {
    'use strict';
    const rtc = globalThis.__rtc, { native, token, slots, slot, fire } = rtc;
    const tracks = globalThis.__mediaTracks, { RTCIceCandidate } = globalThis;
    const DIRECTIONS = ['sendrecv', 'sendonly', 'recvonly', 'inactive'];

    const capabilities = kind => {
        const known = JSON.parse(native('peerCapabilities', String(kind)));
        if (!known) return null;
        const seen = new Set();
        return {
            codecs: known.codecs.map(codec => describe(kind, codec)).filter(codec => {
                // Resending is one ability, whichever format it goes with.
                if (/\/rtx$/i.test(codec.mimeType)) delete codec.sdpFmtpLine;
                const key = JSON.stringify(codec);
                return !seen.has(key) && seen.add(key);
            }),
            headerExtensions: known.headerExtensions
        };
    };
    const describe = (kind, codec) => {
        const described = { mimeType: `${kind}/${codec.name}`, clockRate: codec.clockRate };
        if (codec.channels) described.channels = codec.channels;
        if (codec.sdpFmtpLine) described.sdpFmtpLine = codec.sdpFmtpLine;
        return described;
    };
    const parameters = state => ({
        codecs: state.known.codecs.map(codec => ({ payloadType: codec.payloadType, ...describe(state.known.kind, codec) })),
        headerExtensions: state.known.extensions.map(([id, uri]) => ({ id, uri, encrypted: false })),
        rtcp: { cname: '', reducedSize: true }
    });

    class RTCDtlsTransport extends EventTarget {
        constructor(key, iceTransport) {
            super();
            if (key !== token) throw new TypeError('Illegal constructor');
            slots.set(this, { iceTransport, state: 'new' });
        }
        getRemoteCertificates() { slot(this); return []; }
    }
    rtc.readers(RTCDtlsTransport, ['iceTransport', 'state']);
    rtc.handlers(RTCDtlsTransport, ['statechange', 'error']);
    class RTCIceTransport extends EventTarget {
        constructor(key) {
            super();
            if (key !== token) throw new TypeError('Illegal constructor');
            slots.set(this, { state: 'new', gatheringState: 'new', component: 'rtp' });
        }
        get role() {
            const { known } = slot(this);
            return !known || known.ice === 'new' ? 'unknown' : known.controlling ? 'controlling' : 'controlled';
        }
        getLocalCandidates() { return candidates(this, 'Local'); }
        getRemoteCandidates() { return candidates(this, 'Remote'); }
        getSelectedCandidatePair() {
            const path = slot(this).known?.path;
            if (!path) return null;
            const [local, remote] = ['Local', 'Remote'].map((side, index) =>
                candidates(this, side).find(candidate => candidate.port === path[index]));
            // A path that the other side opened itself has no candidate to show.
            return local && remote ? new RTCIceCandidatePair(token, { local, remote }) : null;
        }
        getLocalParameters() { return iceParameters(this, 'Local'); }
        getRemoteParameters() { return iceParameters(this, 'Remote'); }
    }
    class RTCIceCandidatePair {
        constructor(key, values) {
            if (key !== token) throw new TypeError('Illegal constructor');
            slots.set(this, values);
        }
    }
    rtc.readers(RTCIceCandidatePair, ['local', 'remote']);
    // The descriptions hold everything about the transport.
    const lines = (transport, side) => {
        const { known } = slot(transport), text = (known?.['pending' + side] ?? known?.['current' + side])?.sdp;
        return text?.split('\r\n') ?? [];
    };
    const candidates = (transport, side) => {
        let sdpMid = null, sdpMLineIndex = -1;
        const own = lines(transport, side), found = [];
        const usernameFragment = iceParameters(transport, side)?.usernameFragment;
        const mids = own.filter(line => line.startsWith('a=mid:')).map(line => line.slice(6));
        for (const line of own) {
            if (line.startsWith('m=')) sdpMid = mids[++sdpMLineIndex] ?? null;
            else if (line.startsWith('a=candidate:'))
                found.push(new RTCIceCandidate({ candidate: line.slice(2), sdpMid, sdpMLineIndex,
                    usernameFragment }));
        }
        return found;
    };
    const iceParameters = (transport, side) => {
        const own = lines(transport, side), find = name => own.find(line => line.startsWith(name))?.slice(name.length);
        const usernameFragment = find('a=ice-ufrag:');
        return usernameFragment === undefined ? null : { usernameFragment, password: find('a=ice-pwd:') };
    };
    rtc.readers(RTCIceTransport, ['state', 'gatheringState', 'component']);
    rtc.handlers(RTCIceTransport, ['statechange', 'gatheringstatechange', 'selectedcandidatepairchange']);
    class RTCSctpTransport extends EventTarget {
        constructor(key, transport) {
            super();
            if (key !== token) throw new TypeError('Illegal constructor');
            slots.set(this, { transport, state: 'connecting', maxMessageSize: 0, maxChannels: 1024 });
        }
    }
    rtc.readers(RTCSctpTransport, ['transport', 'state', 'maxMessageSize', 'maxChannels']);
    rtc.handlers(RTCSctpTransport, ['statechange']);

    class RTCRtpSender {
        constructor(key, state) {
            if (key !== token) throw new TypeError('Illegal constructor');
            slots.set(this, state);
        }
        get track() { return slot(this).track; }
        get transport() { const state = slot(this); return state.known.mid === null ? null : state.connection.transport; }
        get dtmf() { slot(this); return null; }
        static getCapabilities(kind) { return capabilities(kind); }
        getParameters() {
            const state = slot(this);
            state.transaction = String(++state.transactions);
            return { transactionId: state.transaction, encodings: state.encodings.map(each => ({ ...each })),
                ...parameters(state) };
        }
        setParameters(values) {
            const state = slot(this);
            try {
                const { transactionId, encodings } = rtc.dictionary(values, 'RTCRtpSendParameters');
                if (state.connection.closed || state.known.stopping)
                    throw new DOMException('The transceiver is stopped', 'InvalidStateError');
                if (state.transaction === null)
                    throw new DOMException('getParameters was not called', 'InvalidStateError');
                if (transactionId !== state.transaction || encodings?.length !== state.encodings.length)
                    throw new DOMException('The parameters are not the current ones', 'InvalidModificationError');
                const next = [...encodings].map(readEncoding);
                state.transaction = null;
                state.encodings = next;
                sending(state);
                return Promise.resolve();
            } catch (error) { return Promise.reject(error); }
        }
        replaceTrack(track) {
            const state = slot(this);
            if (track !== null && !tracks.isTrack(track))
                return Promise.reject(new TypeError('replaceTrack requires a MediaStreamTrack or null'));
            if (track && track.kind !== state.known.kind)
                return Promise.reject(new TypeError('The track is of another kind'));
            return state.connection.chain(() => {
                if (state.known.stopping)
                    throw new DOMException('The transceiver is stopped', 'InvalidStateError');
                state.track = track;
                sending(state);
            });
        }
        setStreams(...streams) {
            const state = slot(this);
            state.connection.call('setStreams', { id: state.known.id, streams: streamIds(streams) });
        }
        getStats() { return slot(this).connection.stats(); }
    }
    class RTCRtpReceiver {
        constructor(key, state) {
            if (key !== token) throw new TypeError('Illegal constructor');
            slots.set(this, state);
        }
        get track() { return slot(this).received; }
        get transport() { const state = slot(this); return state.known.mid === null ? null : state.connection.transport; }
        static getCapabilities(kind) { return capabilities(kind); }
        getParameters() { return parameters(slot(this)); }
        getContributingSources() { slot(this); return []; }
        getSynchronizationSources() { slot(this); return []; }
        getStats() { return slot(this).connection.stats(); }
    }
    class RTCRtpTransceiver {
        constructor(key, state) {
            if (key !== token) throw new TypeError('Illegal constructor');
            slots.set(this, state);
        }
        get mid() { return slot(this).known.mid; }
        get sender() { return slot(this).sender; }
        get receiver() { return slot(this).receiver; }
        get direction() { const { known } = slot(this); return known.stopping ? 'stopped' : known.direction; }
        set direction(value) {
            const state = slot(this);
            if (!DIRECTIONS.includes(String(value))) return;
            state.connection.call('setDirection', { id: state.known.id, direction: String(value) });
        }
        get currentDirection() {
            const { known, stopped } = slot(this);
            return stopped ? 'stopped' : known.current;
        }
        stop() {
            const state = slot(this);
            if (state.connection.closed) throw new DOMException('The connection is closed', 'InvalidStateError');
            if (state.known.stopping) return;
            state.connection.call('stopTransceiver', { id: state.known.id });
            tracks.end(state.received, true);
        }
        setCodecPreferences(codecs) {
            const state = slot(this);
            const list = [...codecs].map(codec => ({ mimeType: String(codec.mimeType), clockRate: Number(codec.clockRate),
                channels: codec.channels, sdpFmtpLine: codec.sdpFmtpLine }));
            state.connection.call('setCodecs', { id: state.known.id, codecs: list });
        }
    }
    rtc.expose(RTCDtlsTransport, RTCIceTransport, RTCIceCandidatePair, RTCSctpTransport, RTCRtpSender, RTCRtpReceiver, RTCRtpTransceiver);

    const readEncoding = value => {
        const encoding = rtc.dictionary(value, 'RTCRtpEncodingParameters'), read = { active: encoding.active !== false };
        for (const name of ['maxBitrate', 'maxFramerate', 'scaleResolutionDownBy'])
            if (encoding[name] !== undefined) {
                read[name] = Number(encoding[name]);
                if (!(read[name] >= 0)) throw new TypeError(`Invalid ${name}`);
            }
        if (read.scaleResolutionDownBy < 1) throw new RangeError('scaleResolutionDownBy must be at least 1');
        return read;
    };
    const streamIds = streams => streams.map(stream => {
        if (!(stream instanceof MediaStream)) throw new TypeError('Expected MediaStream');
        return stream.id;
    });
    // Tells the host which local track feeds a sender now.
    const sending = state => {
        const current = state.known.current, live = !state.stopped && (current === 'sendrecv' || current === 'sendonly');
        const [encoding] = state.encodings, track = live && encoding.active && state.track?.readyState === 'live' ? state.track : null;
        const source = track ? tracks.sourceOf(track) : 0;
        const next = JSON.stringify({ kind: state.known.kind, codec: state.known.codecs[0],
            peer: state.known.peerParameters, encoding,
            enabled: track?.enabled, track: track?.id });
        if (next === state.sending) return;
        state.sending = next;
        native('peerSendTrack', state.connection.id, state.known.id, source, next);
    };

    // The states of all live transceivers, to follow their tracks.
    const senders = new Set();
    tracks.observers.add(object => {
        for (const state of senders) if (state.track === object) sending(state);
    });

    const create = (connection, known, options = {}) => {
        const state = {
            connection, known, track: options.track ?? null, encodings: options.encodings ?? [{ active: true }],
            transaction: null, transactions: 0, streams: [], stopped: false, sending: null
        };
        state.media = Number(native('peerReceiver', connection.id, known.id));
        const enable = (track, enabled) =>
            native('mediaCaptureEnable', state.media, track.kind === 'video' ? 1 : 2, enabled), stop = () => {};
        senders.add(state);
        state.received = tracks.create({ id: state.media, enable, stop }, known.kind,
            { muted: true, ...known.remoteTrack ? { id: known.remoteTrack } : {} });
        state.sender = new RTCRtpSender(token, state);
        state.receiver = new RTCRtpReceiver(token, state);
        state.transceiver = new RTCRtpTransceiver(token, state);
        connection.transceivers.set(known.id, state);
        return state;
    };
    const stopped = (connection, state) => {
        state.stopped = true;
        senders.delete(state);
        state.known = { ...state.known, stopping: true, current: null, mid: null };
        sending(state);
        connection.transceivers.delete(state.known.id);
        tracks.end(state.received, true);
    };

    rtc.media = {
        DIRECTIONS, readEncoding, streamIds, slot,
        transports() {
            const ice = new RTCIceTransport(token);
            return { ice, dtls: new RTCDtlsTransport(token, ice) };
        },
        sctp: transport => new RTCSctpTransport(token, transport),
        isSender: value => value instanceof RTCRtpSender && slots.has(value),
        // Follows the list of transceivers that the host has now. `options` go to a new one.
        follow(connection, list, options) {
            const present = new Set();
            for (const known of list) {
                present.add(known.id);
                const state = connection.transceivers.get(known.id);
                if (!state) create(connection, known, options);
                else { state.known = known; sending(state); }
            }
            for (const [id, state] of [...connection.transceivers])
                if (!present.has(id)) stopped(connection, state);
        },
        // The tracks that a description of the other side began or ended.
        received(connection, target, { added, removed }, Event) {
            const announced = [];
            for (const id of [...removed, ...added]) {
                const state = connection.transceivers.get(id);
                if (!state) continue;
                const known = state.known, before = new Set(state.streams);
                const streams = known.receiving ? known.remoteStreams.map(id => {
                    if (!connection.streams.has(id)) connection.streams.set(id, tracks.stream(id));
                    return connection.streams.get(id);
                }) : [];
                if (!known.receiving) tracks.mute(state.received, true);
                for (const stream of before) if (!streams.includes(stream)) tracks.remove(stream, state.received);
                for (const stream of streams) if (!before.has(stream)) tracks.add(stream, state.received);
                if (known.receiving && !state.announced) announced.push([state, streams]);
                state.announced = known.receiving;
                state.streams = streams;
            }
            for (const [state, streams] of announced)
                fire(target, new Event('track', { receiver: state.receiver, track: state.received, streams,
                    transceiver: state.transceiver }));
        },
        arrived(connection, id) {
            const state = connection.transceivers.get(id);
            if (state) tracks.mute(state.received, false);
        },
        close(connection) {
            for (const state of [...connection.transceivers.values()]) {
                state.stopped = true;
                senders.delete(state);
                state.known = { ...state.known, stopping: true, current: null };
                tracks.end(state.received, true);
            }
        }
    };
})();
