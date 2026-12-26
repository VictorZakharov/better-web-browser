// RTCPeerConnection. The host negotiates and connects; this mirrors what it reports, in the
// order in which it happened.
// https://www.w3.org/TR/webrtc/#rtcpeerconnection-interface
(() => {
    'use strict';
    const rtc = globalThis.__rtc, { native, token, slots, slot, fire, failure, dictionary, choice } = rtc;
    const { media } = rtc, tracks = globalThis.__mediaTracks;
    const { RTCSessionDescription, RTCIceCandidate, RTCPeerConnectionIceEvent, RTCPeerConnectionIceErrorEvent,
        RTCTrackEvent, RTCCertificate, RTCStatsReport } = globalThis;
    const later = globalThis.setTimeout, cancel = globalThis.clearTimeout, clock = () => performance.now();
    const connections = new Map(), certificates = new WeakMap();
    const closedError = () => new DOMException('The connection is closed', 'InvalidStateError');

    const readServers = list => [...list ?? []].flatMap(value => {
        const server = dictionary(value, 'RTCIceServer');
        if (server.urls === undefined && server.url === undefined) throw new TypeError('RTCIceServer requires urls');
        const urls = server.urls ?? server.url;
        const each = typeof urls === 'string' ? [urls] : [...urls].map(String);
        if (!each.length) throw new DOMException('RTCIceServer has no url', 'SyntaxError');
        return { urls: each, given: urls, username: server.username, credential: server.credential };
    });
    const readConfiguration = value => {
        const init = dictionary(value, 'RTCConfiguration');
        const configuration = {
            iceServers: readServers(init.iceServers),
            iceTransportPolicy: choice(init.iceTransportPolicy ?? 'all', ['all', 'relay'], 'RTCIceTransportPolicy'),
            bundlePolicy: choice(init.bundlePolicy ?? 'balanced', ['balanced', 'max-compat', 'max-bundle'],
                'RTCBundlePolicy'),
            rtcpMuxPolicy: choice(init.rtcpMuxPolicy ?? 'require', ['require'], 'RTCRtcpMuxPolicy'),
            iceCandidatePoolSize: Number(init.iceCandidatePoolSize ?? 0) & 255,
            certificates: [...init.certificates ?? []]
        };
        for (const certificate of configuration.certificates) {
            if (!certificates.has(certificate)) throw new TypeError('Expected RTCCertificate');
            if (certificate.expires < Date.now())
                throw new DOMException('A certificate has expired', 'InvalidAccessError');
        }
        return configuration;
    };
    const forHost = configuration => ({
        servers: configuration.iceServers.flatMap(({ urls, username, credential }) =>
            urls.map(url => ({ url, username, credential }))),
        relay: configuration.iceTransportPolicy === 'relay',
        ...configuration.certificates.length ? { certificate: certificates.get(configuration.certificates[0]) } : {}
    });

    // One connection as the scripts of senders and channels use it.
    class Connection {
        constructor(target, configuration) {
            const created = JSON.parse(native('peerCreate', JSON.stringify(forHost(configuration))));
            if (created.error) throw failure(created.error);
            Object.assign(this, {
                target, configuration, id: created.id, known: created.snapshot, closed: false,
                channels: new Map(), transceivers: new Map(), streams: new Map(), queue: [], waiting: 0,
                last: Promise.resolve(), negotiation: false, timer: 0, due: Infinity, sctp: null,
                states: { gathering: 'new', ice: 'new', dtls: 'new', connection: 'new' }, scheduled: false
            });
            ({ ice: this.ice, dtls: this.transport } = media.transports());
            slot(this.ice).known = this.known;
            connections.set(this.id, this);
        }
        call(method, value, options) {
            return this.accept(native('peerCall', this.id, method, JSON.stringify(value ?? {})), options);
        }
        send(channel, data) { this.accept(native('peerSend', this.id, channel, data)); }
        // Takes over a report. Its events wait for a task of their own.
        accept(values, options) {
            const report = this.note(values, options);
            if (report.events.length && !this.scheduled) {
                this.scheduled = true;
                later(() => { this.scheduled = false; this.drain(); }, 0);
            }
            if (report.error) throw failure(report.error);
            return report.value;
        }
        note(values, options) {
            const report = JSON.parse(values[0]);
            report.events ??= [];
            for (const event of report.events) {
                if (event.bytes) event.data = values[event.bytes];
                rtc.noteChannel(this.channels, event);
            }
            const snapshot = report.snapshot;
            if (snapshot) {
                const path = String(this.known.path);
                this.known = slot(this.ice).known = snapshot;
                if (String(snapshot.path) !== path) report.events.push({ type: 'path' });
                media.follow(this, snapshot.transceivers, options);
                const { gathering, ice, dtls, connection } = snapshot;
                const states = { gathering, ice, dtls, connection, size: snapshot.maxMessageSize };
                // Candidates come between the start and the end of gathering.
                if (gathering === 'complete') {
                    report.events.unshift({ type: 'states', states: { ...states, gathering: null } });
                    report.events.push({ type: 'states', states });
                } else report.events.unshift({ type: 'states', states });
            }
            this.queue.push(...report.events);
            if (report.next !== undefined) this.wake(report.next);
            return report;
        }
        wake(delay) {
            if (this.closed) return;
            const due = delay === null ? Infinity : clock() + delay;
            // A call that comes too early does no harm, so a later time needs no new timer.
            if (due >= this.due) return;
            cancel(this.timer);
            this.due = due;
            this.timer = later(() => {
                this.due = Infinity;
                if (!this.closed) this.receive(native('peerCall', this.id, 'step', '{}'));
            }, delay);
        }
        receive(values) {
            this.note(values);
            this.drain();
        }
        drain() {
            while (this.queue.length && !this.closed) this.handle(this.queue.shift());
        }
        handle(event) {
            const target = this.target;
            if (event.type === 'states') this.follow(event.states);
            else if (event.type === 'negotiationneeded') this.checkNegotiation();
            else if (event.type === 'candidate') {
                const candidate = new RTCIceCandidate({ candidate: event.candidate, sdpMid: event.mid,
                    sdpMLineIndex: event.index, usernameFragment: event.user });
                fire(target, new RTCPeerConnectionIceEvent('icecandidate', { candidate }));
            } else if (event.type === 'candidateerror')
                fire(target, new RTCPeerConnectionIceErrorEvent('icecandidateerror',
                    { url: event.url, errorCode: event.code, errorText: event.text }));
            else if (event.type === 'path') fire(this.ice, new Event('selectedcandidatepairchange'));
            else if (event.type === 'arrived') media.arrived(this, event.transceiver);
            else rtc.channelEvent(target, this, this.channels, event);
        }
        follow({ gathering, ice, dtls, connection, size }) {
            const { states, target } = this;
            const change = (name, value, object, property, ...events) => {
                if (value === null || states[name] === value) return;
                states[name] = value;
                if (object) slot(object)[property] = value;
                for (const [receiver, type] of events) if (!this.closed) fire(receiver, new Event(type));
            };
            change('gathering', gathering, this.ice, 'gatheringState',
                [this.ice, 'gatheringstatechange'], [target, 'icegatheringstatechange']);
            if (gathering === 'complete' && !this.ended) {
                this.ended = true;
                fire(target, new RTCPeerConnectionIceEvent('icecandidate', { candidate: null }));
            } else if (gathering === 'gathering') this.ended = false;
            change('ice', ice, this.ice, 'state', [this.ice, 'statechange'], [target, 'iceconnectionstatechange']);
            change('dtls', dtls, this.transport, 'state', [this.transport, 'statechange']);
            if (this.sctp) {
                slot(this.sctp).maxMessageSize = size;
                change('sctp', dtls === 'connected' ? 'connected' : dtls === 'closed' || dtls === 'failed'
                    ? 'closed' : 'connecting', this.sctp, 'state', [this.sctp, 'statechange']);
            }
            change('connection', connection, null, '', [target, 'connectionstatechange']);
        }
        checkNegotiation() {
            if (this.closed) return;
            if (this.waiting) { this.negotiation = true; return; }
            this.negotiation = false;
            if (this.call('needsNegotiation')) fire(this.target, new Event('negotiationneeded'));
        }
        // https://www.w3.org/TR/webrtc/#dfn-chain
        chain(operation) {
            if (this.closed) return Promise.reject(closedError());
            const run = async () => {
                if (this.closed) return new Promise(() => {});
                return operation();
            };
            const result = this.waiting++ ? this.last.then(run) : run();
            const finished = () => {
                if (!--this.waiting && this.negotiation)
                    later(() => { if (this.negotiation) this.checkNegotiation(); }, 0);
            };
            this.last = result.then(finished, finished);
            // Nothing settles after the connection was closed.
            return new Promise((resolve, reject) => result.then(value => { if (!this.closed) resolve(value); },
                error => { if (!this.closed) reject(error); }));
        }
        async describe(method, init) {
            const before = this.known.signaling;
            const changes = this.call(method, init);
            if (this.known.sctp && !this.sctp) this.sctp = media.sctp(this.transport);
            if (this.known.signaling !== before) fire(this.target, new Event('signalingstatechange'));
            if (changes) media.received(this, this.target, changes, RTCTrackEvent);
        }
        async stats() {
            if (this.closed) return new RTCStatsReport(token, []);
            const numbers = this.call('statistics'), timestamp = performance.timeOrigin + performance.now();
            const channels = [...this.channels].map(([number, channel]) => ({
                id: `D${number}`, timestamp, type: 'data-channel', label: channel.label, protocol: channel.protocol,
                dataChannelIdentifier: channel.id, state: channel.readyState
            }));
            return new RTCStatsReport(token, [
                { id: 'P', timestamp, type: 'peer-connection', dataChannelsOpened: channels.length },
                { id: 'T', timestamp, type: 'transport', bytesSent: numbers.bytesSent, bytesReceived: numbers.bytesReceived,
                    packetsSent: numbers.packetsSent, packetsReceived: numbers.packetsReceived,
                    dtlsState: this.states.dtls, iceState: this.states.ice, localCertificateId: 'C' },
                { id: 'C', timestamp, type: 'certificate', fingerprintAlgorithm: 'sha-256',
                    fingerprint: this.known.fingerprint.replace(/^sha-256 /i, '') },
                ...channels
            ]);
        }
    }

    const internal = new WeakMap();
    const of = object => {
        const connection = internal.get(object);
        if (!connection) throw new TypeError('Illegal invocation');
        return connection;
    };
    // The older forms with callbacks return a promise of nothing.
    const legacy = (promise, success, failed) => {
        promise.then(value => success(value), error => failed(error));
        return Promise.resolve();
    };
    const described = value => value && Object.freeze(new RTCSessionDescription(value));
    const guarded = operation => {
        try { return Promise.resolve(operation()); } catch (error) { return Promise.reject(error); }
    };

    class RTCPeerConnection extends EventTarget {
        constructor(configuration) {
            super();
            internal.set(this, new Connection(this, readConfiguration(configuration)));
        }
        static async generateCertificate(algorithm) {
            const name = String(typeof algorithm === 'string' ? algorithm : algorithm?.name).toUpperCase();
            if (name !== 'ECDSA' || typeof algorithm === 'string' || String(algorithm.namedCurve) !== 'P-256')
                throw new DOMException('Only ECDSA with P-256 is supported', 'NotSupportedError');
            const made = JSON.parse(native('peerCertificate'));
            if (made.error) throw failure(made.error);
            const wanted = Number(algorithm.expires);
            const expires = wanted >= 0 ? Math.min(made.expires, Date.now() + wanted) : made.expires;
            const certificate = new RTCCertificate(token, { expires, fingerprint: made.fingerprint });
            certificates.set(certificate, made.index);
            return certificate;
        }
        createOffer(...args) {
            return guarded(() => {
                const connection = of(this), callbacks = typeof args[0] === 'function';
                const options = dictionary(callbacks ? args[2] : args[0], 'RTCOfferOptions');
                const offer = connection.chain(() => {
                    for (const kind of ['audio', 'video']) receive(connection, kind,
                        options[kind === 'audio' ? 'offerToReceiveAudio' : 'offerToReceiveVideo']);
                    return { type: 'offer', sdp: connection.call('createOffer', { iceRestart: !!options.iceRestart }) };
                });
                return callbacks ? legacy(offer, args[0], args[1]) : offer;
            });
        }
        createAnswer(...args) {
            return guarded(() => {
                const connection = of(this);
                const answer = connection.chain(() => ({ type: 'answer', sdp: connection.call('createAnswer') }));
                return typeof args[0] === 'function' ? legacy(answer, args[0], args[1]) : answer;
            });
        }
        setLocalDescription(description, ...callbacks) {
            return guarded(() => {
                const connection = of(this), init = dictionary(description, 'RTCLocalSessionDescriptionInit');
                const type = init.type === undefined ? undefined : choice(init.type, rtc.TYPES, 'RTCSdpType');
                const done = connection.chain(() => connection.describe('setLocal', { type, sdp: String(init.sdp ?? '') }));
                return typeof callbacks[0] === 'function' ? legacy(done, ...callbacks) : done;
            });
        }
        setRemoteDescription(description, ...callbacks) {
            return guarded(() => {
                const connection = of(this), init = dictionary(description, 'RTCSessionDescriptionInit');
                const type = choice(init.type, rtc.TYPES, 'RTCSdpType');
                const done = connection.chain(() => connection.describe('setRemote', { type, sdp: String(init.sdp ?? '') }));
                return typeof callbacks[0] === 'function' ? legacy(done, ...callbacks) : done;
            });
        }
        addIceCandidate(value, ...callbacks) {
            return guarded(() => {
                const connection = of(this), candidate = rtc.readCandidate(value);
                if (candidate.candidate && candidate.sdpMid === null && candidate.sdpMLineIndex === null)
                    throw new TypeError('A candidate needs sdpMid or sdpMLineIndex');
                const added = connection.chain(() => {
                    connection.call('addCandidate', { candidate: candidate.candidate, mid: candidate.sdpMid,
                        index: candidate.sdpMLineIndex, user: candidate.usernameFragment });
                });
                return typeof callbacks[0] === 'function' ? legacy(added, ...callbacks) : added;
            });
        }
        get localDescription() { const { known } = of(this); return described(known.pendingLocal ?? known.currentLocal); }
        get currentLocalDescription() { return described(of(this).known.currentLocal); }
        get pendingLocalDescription() { return described(of(this).known.pendingLocal); }
        get remoteDescription() { const { known } = of(this); return described(known.pendingRemote ?? known.currentRemote); }
        get currentRemoteDescription() { return described(of(this).known.currentRemote); }
        get pendingRemoteDescription() { return described(of(this).known.pendingRemote); }
        get signalingState() { const connection = of(this); return connection.closed ? 'closed' : connection.known.signaling; }
        get iceGatheringState() { return of(this).states.gathering; }
        get iceConnectionState() { return of(this).states.ice; }
        get connectionState() { return of(this).states.connection; }
        get canTrickleIceCandidates() {
            const { known } = of(this), remote = known.pendingRemote ?? known.currentRemote;
            return remote ? /^a=ice-options:.*\btrickle\b/m.test(remote.sdp) : null;
        }
        get sctp() { return of(this).sctp; }
        restartIce() { const connection = of(this); if (!connection.closed) connection.call('restartIce'); }
        getConfiguration() {
            const { configuration } = of(this);
            return {
                ...configuration, certificates: [...configuration.certificates],
                iceServers: configuration.iceServers.map(({ given, username, credential }) => ({
                    urls: given, ...username === undefined ? {} : { username },
                    ...credential === undefined ? {} : { credential }
                }))
            };
        }
        setConfiguration(value) {
            const connection = of(this), next = readConfiguration(value), old = connection.configuration;
            if (connection.closed) throw closedError();
            const same = !next.certificates.length || next.certificates.length === old.certificates.length &&
                next.certificates.every((certificate, index) => certificate === old.certificates[index]);
            if (!same || next.bundlePolicy !== old.bundlePolicy)
                throw new DOMException('Certificates and bundlePolicy cannot change', 'InvalidModificationError');
            connection.call('configure', forHost({ ...next, certificates: [] }));
            connection.configuration = { ...next, certificates: old.certificates };
        }
        createDataChannel(label, options) {
            const connection = of(this);
            if (!arguments.length) throw new TypeError('createDataChannel requires a label');
            if (connection.closed) throw closedError();
            return rtc.createChannel(connection, connection.channels, String(label), options);
        }
        getTransceivers() { return [...of(this).transceivers.values()].map(state => state.transceiver); }
        getSenders() { return [...of(this).transceivers.values()].map(state => state.sender); }
        getReceivers() { return [...of(this).transceivers.values()].map(state => state.receiver); }
        addTransceiver(source, options) {
            const connection = of(this), track = tracks.isTrack(source) ? source : null;
            const kind = track ? track.kind : choice(source, ['audio', 'video'], 'track kind');
            const init = dictionary(options, 'RTCRtpTransceiverInit');
            const direction = choice(init.direction ?? 'sendrecv', media.DIRECTIONS, 'RTCRtpTransceiverDirection');
            const encodings = [...init.sendEncodings ?? []].map(media.readEncoding);
            // One encoding is sent; the specification lets a browser drop the rest.
            const id = connection.call('addTransceiver', { kind, direction, track: track?.id ?? crypto.randomUUID(),
                streams: media.streamIds([...init.streams ?? []]) },
                { track, encodings: encodings.length ? encodings.slice(0, 1) : undefined });
            return connection.transceivers.get(id).transceiver;
        }
        addTrack(track, ...streams) {
            const connection = of(this);
            if (!tracks.isTrack(track)) throw new TypeError('addTrack requires a MediaStreamTrack');
            const ids = media.streamIds(streams);
            if (connection.closed) throw closedError();
            const states = [...connection.transceivers.values()];
            if (states.some(state => state.track === track && !state.known.stopping))
                throw new DOMException('The track is sent already', 'InvalidAccessError');
            // Which senders cannot be taken over is known only here.
            const used = states.filter(state => state.track || state.sent).map(state => state.known.id);
            const id = connection.call('addTrack', { kind: track.kind, direction: 'sendrecv', track: track.id,
                streams: ids, byAddTrack: true, used }, { track });
            const state = connection.transceivers.get(id);
            state.track = track;
            state.sent = true;
            media.follow(connection, connection.known.transceivers);
            return state.sender;
        }
        removeTrack(sender) {
            const connection = of(this);
            if (!media.isSender(sender)) throw new TypeError('removeTrack requires an RTCRtpSender');
            if (connection.closed) throw closedError();
            const state = slot(sender);
            if (state.connection !== connection)
                throw new DOMException('The sender belongs to another connection', 'InvalidAccessError');
            if (!state.track || state.stopped || state.known.stopping) return;
            state.track = null;
            const { id, direction } = state.known;
            const next = { sendrecv: 'recvonly', sendonly: 'inactive' }[direction] ?? direction;
            connection.call('setDirection', { id, direction: next });
        }
        getStats(...args) {
            return guarded(() => {
                const connection = of(this);
                return typeof args[0] === 'function' ? legacy(connection.stats(), args[0], args[1] ?? (() => {}))
                    : connection.stats();
            });
        }
        close() {
            const connection = of(this);
            if (connection.closed) return;
            connection.closed = true;
            cancel(connection.timer);
            const report = JSON.parse(native('peerCall', connection.id, 'close', '{}')[0]);
            if (report.snapshot) connection.known = { ...report.snapshot, signaling: 'closed' };
            connection.queue.length = 0;
            media.close(connection);
            rtc.closeChannels(connection.channels);
            Object.assign(connection.states, { ice: 'closed', dtls: 'closed', connection: 'closed' });
            slot(connection.ice).state = 'closed';
            slot(connection.transport).state = 'closed';
            if (connection.sctp) slot(connection.sctp).state = 'closed';
            connections.delete(connection.id);
        }
    }
    // https://www.w3.org/TR/webrtc/#legacy-configuration-extensions
    const receive = (connection, kind, wanted) => {
        if (wanted === undefined) return;
        const states = [...connection.transceivers.values()].filter(({ known }) => known.kind === kind && !known.stopping);
        if (!wanted) {
            for (const { known: { id, direction } } of states) {
                const next = { sendrecv: 'sendonly', recvonly: 'inactive' }[direction];
                if (next) connection.call('setDirection', { id, direction: next });
            }
        } else if (!states.some(({ known }) => /recv/.test(known.direction)))
            connection.target.addTransceiver(kind, { direction: 'recvonly' });
    };
    rtc.handlers(RTCPeerConnection, ['negotiationneeded', 'icecandidate', 'icecandidateerror', 'signalingstatechange',
        'iceconnectionstatechange', 'icegatheringstatechange', 'connectionstatechange', 'track', 'datachannel']);
    rtc.expose(RTCPeerConnection);
    Object.defineProperty(globalThis, 'webkitRTCPeerConnection',
        { value: RTCPeerConnection, writable: true, configurable: true });
    globalThis.__receivePeerConnection = (id, values) => {
        const connection = connections.get(Number(id));
        if (connection && !connection.closed) connection.receive(values);
    };
    delete globalThis.__rtc;
    delete globalThis.__mediaTracks;
})();
