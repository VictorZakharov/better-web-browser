// The values that RTCPeerConnection takes and returns, its events, and what the scripts after
// this one share.
// https://www.w3.org/TR/webrtc/
globalThis.__rtc = (() => {
    'use strict';
    const native = globalThis.__hostCall, trusted = globalThis.__markTrustedEvent;
    const token = Symbol('RTC');
    const { handlers } = globalThis.__mediaTracks;
    const dictionary = (value, name) => {
        if (value === undefined || value === null) return {};
        if (typeof value !== 'object' && typeof value !== 'function')
            throw new TypeError(`${name} must be a dictionary`);
        return value;
    };
    const choice = (value, allowed, name) => {
        value = String(value);
        if (!allowed.includes(value)) throw new TypeError(`${value} is not a valid ${name}`);
        return value;
    };
    const short = (value, name) => {
        const number = Number(value);
        if (!Number.isFinite(number) || number < 0 || number > 65535)
            throw new TypeError(`${name} is out of range`);
        return Math.trunc(number);
    };
    const expose = (...interfaces) => {
        for (const Interface of interfaces) {
            Object.defineProperty(Interface.prototype, Symbol.toStringTag,
                { value: Interface.name, configurable: true });
            Object.defineProperty(globalThis, Interface.name,
                { value: Interface, writable: true, configurable: true });
        }
    };
    // Accessors for the members of `initial`, which only this script can fill in.
    const slots = new WeakMap();
    const slot = object => {
        const values = slots.get(object);
        if (!values) throw new TypeError('Illegal invocation');
        return values;
    };
    const readers = (Interface, names) => {
        for (const name of names)
            Object.defineProperty(Interface.prototype, name, {
                configurable: true, enumerable: true, get() { return slot(this)[name]; }
            });
    };

    const DETAILS = ['data-channel-failure', 'dtls-failure', 'fingerprint-failure', 'sctp-failure',
        'sdp-syntax-error', 'hardware-encoder-not-available', 'hardware-encoder-error'];
    class RTCError extends DOMException {
        constructor(options, message = '') {
            super(message, 'OperationError');
            const init = dictionary(options, 'RTCErrorInit');
            slots.set(this, {
                errorDetail: choice(init.errorDetail, DETAILS, 'RTCErrorDetailType'),
                sdpLineNumber: init.sdpLineNumber ?? null,
                sctpCauseCode: init.sctpCauseCode ?? null,
                receivedAlert: init.receivedAlert ?? null,
                sentAlert: init.sentAlert ?? null
            });
        }
    }
    readers(RTCError, ['errorDetail', 'sdpLineNumber', 'sctpCauseCode', 'receivedAlert', 'sentAlert']);
    const failure = ({ name, message }) => name === 'TypeError' ? new TypeError(message)
        : name === 'RTCError' ? new RTCError({ errorDetail: 'sdp-syntax-error' }, message)
            : new DOMException(message, name);

    const TYPES = ['offer', 'pranswer', 'answer', 'rollback'];
    class RTCSessionDescription {
        constructor(init) {
            const description = dictionary(init, 'RTCSessionDescriptionInit');
            slots.set(this, {
                type: choice(description.type, TYPES, 'RTCSdpType'), sdp: String(description.sdp ?? '')
            });
        }
        toJSON() { return { type: this.type, sdp: this.sdp }; }
    }
    readers(RTCSessionDescription, ['type', 'sdp']);

    // https://www.rfc-editor.org/rfc/rfc8839#section-5.1
    const parseCandidate = text => {
        const parsed = { foundation: null, component: null, priority: null, address: null,
            protocol: null, port: null, type: null, tcpType: null, relatedAddress: null, relatedPort: null };
        const fields = text.replace(/^(a=)?candidate:/, '').split(' ').filter(Boolean);
        if (fields.length < 8 || fields[6] !== 'typ') return parsed;
        const extra = name => {
            for (let index = 8; index + 1 < fields.length; index += 2)
                if (fields[index] === name) return fields[index + 1];
            return null;
        };
        const relatedPort = extra('rport');
        return Object.assign(parsed, {
            foundation: fields[0], component: fields[1] === '2' ? 'rtcp' : 'rtp',
            protocol: fields[2].toLowerCase(), priority: Number(fields[3]), address: fields[4],
            port: Number(fields[5]), type: fields[7], tcpType: extra('tcptype'),
            relatedAddress: extra('raddr'), relatedPort: relatedPort === null ? null : Number(relatedPort)
        });
    };
    class RTCIceCandidate {
        constructor(init = {}) {
            const candidate = readCandidate(init);
            if (candidate.sdpMid === null && candidate.sdpMLineIndex === null)
                throw new TypeError('A candidate needs sdpMid or sdpMLineIndex');
            slots.set(this, { ...parseCandidate(candidate.candidate), url: null, ...candidate });
        }
        toJSON() {
            const { candidate, sdpMid, sdpMLineIndex, usernameFragment } = slot(this);
            return { candidate, sdpMid, sdpMLineIndex, usernameFragment };
        }
    }
    readers(RTCIceCandidate, ['candidate', 'sdpMid', 'sdpMLineIndex', 'foundation', 'component',
        'priority', 'address', 'protocol', 'port', 'type', 'tcpType', 'relatedAddress', 'relatedPort',
        'usernameFragment', 'url']);
    function readCandidate(init) {
        const candidate = dictionary(init, 'RTCIceCandidateInit');
        return {
            candidate: String(candidate.candidate ?? ''),
            sdpMid: candidate.sdpMid == null ? null : String(candidate.sdpMid),
            sdpMLineIndex: candidate.sdpMLineIndex == null ? null
                : short(candidate.sdpMLineIndex, 'sdpMLineIndex'),
            usernameFragment: candidate.usernameFragment == null ? null : String(candidate.usernameFragment)
        };
    }

    // An event whose members come from its dictionary.
    const eventInterface = (name, members) => {
        const Interface = { [name]: class extends Event {
            constructor(type, init) {
                super(type, init);
                const values = dictionary(init, `${name}Init`), read = {};
                for (const [member, convert] of Object.entries(members))
                    read[member] = convert(values[member], member);
                slots.set(this, read);
            }
        } }[name];
        readers(Interface, Object.keys(members));
        return Interface;
    };
    const instance = (Interface, nullable = false) => (value, member) => {
        if (value == null && nullable) return null;
        if (!(value instanceof globalThis[Interface])) throw new TypeError(`${member} must be ${Interface}`);
        return value;
    };
    const text = fallback => value => value === undefined ? fallback : value === null ? null : String(value);
    const RTCPeerConnectionIceEvent = eventInterface('RTCPeerConnectionIceEvent',
        { candidate: instance('RTCIceCandidate', true), url: text(null) });
    const RTCPeerConnectionIceErrorEvent = eventInterface('RTCPeerConnectionIceErrorEvent', {
        address: text(null), port: value => value == null ? null : short(value, 'port'), url: text(''),
        errorCode: value => short(value, 'errorCode'), errorText: text('')
    });
    const RTCDataChannelEvent = eventInterface('RTCDataChannelEvent', { channel: instance('RTCDataChannel') });
    const RTCErrorEvent = eventInterface('RTCErrorEvent', { error: instance('RTCError') });
    const RTCTrackEvent = eventInterface('RTCTrackEvent', {
        receiver: instance('RTCRtpReceiver'), track: instance('MediaStreamTrack'),
        streams: value => Object.freeze([...value ?? []]), transceiver: instance('RTCRtpTransceiver')
    });

    class RTCCertificate {
        constructor(key, values) {
            if (key !== token) throw new TypeError('Illegal constructor');
            slots.set(this, values);
        }
        getFingerprints() {
            return [{ algorithm: 'sha-256', value: slot(this).fingerprint.toLowerCase() }];
        }
    }
    readers(RTCCertificate, ['expires']);

    class RTCStatsReport {
        #entries;
        constructor(key, entries) {
            if (key !== token) throw new TypeError('Illegal constructor');
            this.#entries = new Map(entries.map(entry => [entry.id, entry]));
        }
        get size() { return this.#entries.size; }
        get(id) { return this.#entries.get(String(id)); }
        has(id) { return this.#entries.has(String(id)); }
        keys() { return this.#entries.keys(); }
        values() { return this.#entries.values(); }
        entries() { return this.#entries.entries(); }
        forEach(callback, receiver) {
            this.#entries.forEach((value, key) => callback.call(receiver, value, key, this));
        }
    }
    Object.defineProperty(RTCStatsReport.prototype, Symbol.iterator,
        { value: RTCStatsReport.prototype.entries, writable: true, configurable: true });

    expose(RTCError, RTCSessionDescription, RTCIceCandidate, RTCPeerConnectionIceEvent,
        RTCPeerConnectionIceErrorEvent, RTCDataChannelEvent, RTCErrorEvent, RTCTrackEvent,
        RTCCertificate, RTCStatsReport);
    return {
        native, token, handlers, dictionary, choice, short, expose, slots, slot, readers, failure,
        readCandidate, TYPES,
        fire: (target, event) => target.dispatchEvent(trusted(event))
    };
})();
