// RTCDataChannel. The connection that owns a channel passes on what the host reports about it.
// https://www.w3.org/TR/webrtc/#rtcdatachannel
(() => {
    'use strict';
    const rtc = globalThis.__rtc, { token, slots, slot, short, fire } = rtc;
    const { RTCDataChannelEvent } = globalThis;
    const encoder = new TextEncoder();
    const MAX_NAME_BYTES = 65535;

    class RTCDataChannel extends EventTarget {
        constructor(key, connection, number, values) {
            super();
            if (key !== token) throw new TypeError('Illegal constructor');
            slots.set(this, {
                connection, number, readyState: 'connecting', id: null, bufferedAmount: 0,
                bufferedAmountLowThreshold: 0, binaryType: 'arraybuffer', reading: null,
                // What the host said last about unsent bytes, and what was sent after that.
                known: 0, added: 0, ...values
            });
        }
        get bufferedAmountLowThreshold() { return slot(this).bufferedAmountLowThreshold; }
        set bufferedAmountLowThreshold(value) { slot(this).bufferedAmountLowThreshold = Number(value) >>> 0; }
        get binaryType() { return slot(this).binaryType; }
        set binaryType(value) {
            const state = slot(this);
            if (value === 'blob' || value === 'arraybuffer') state.binaryType = value;
        }
        send(data) {
            const state = slot(this);
            if (!arguments.length) throw new TypeError('send requires data');
            if (state.readyState !== 'open')
                throw new DOMException('The data channel is not open', 'InvalidStateError');
            if (data instanceof Blob) {
                // Later messages wait, so that they do not overtake this one.
                state.bufferedAmount += data.size;
                const read = (state.reading ?? Promise.resolve()).then(() => data.arrayBuffer()).then(buffer => {
                    state.bufferedAmount -= data.size;
                    transmit(state, new Uint8Array(buffer), buffer.byteLength);
                }).catch(() => {}).then(() => { if (state.reading === read) state.reading = null; });
                state.reading = read;
                return;
            }
            let bytes, size;
            if (ArrayBuffer.isView(data)) bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
            else if (data instanceof ArrayBuffer) bytes = new Uint8Array(data);
            else {
                bytes = String(data);
                size = encoder.encode(bytes).length;
            }
            size ??= bytes.length;
            if (!state.reading) return transmit(state, bytes, size);
            if (typeof bytes !== 'string') bytes = bytes.slice();
            state.bufferedAmount += size;
            const wait = state.reading.then(() => {
                state.bufferedAmount -= size;
                transmit(state, bytes, size);
            }).catch(() => {}).then(() => { if (state.reading === wait) state.reading = null; });
            state.reading = wait;
        }
        close() {
            const state = slot(this);
            if (state.readyState === 'closing' || state.readyState === 'closed') return;
            state.readyState = 'closing';
            const end = () => state.connection.call('closeChannel', { id: state.number });
            if (state.reading) state.reading.then(end); else end();
        }
    }
    rtc.readers(RTCDataChannel, ['label', 'ordered', 'maxPacketLifeTime', 'maxRetransmits', 'protocol',
        'negotiated', 'id', 'readyState', 'bufferedAmount']);
    rtc.handlers(RTCDataChannel, ['open', 'bufferedamountlow', 'error', 'closing', 'close', 'message']);
    rtc.expose(RTCDataChannel);

    const transmit = (state, data, size) => {
        // The library underneath loses count of a message without contents, so none is sent.
        if (!size) return;
        state.bufferedAmount += size;
        state.added += size;
        try { state.connection.send(state.number, data); }
        catch (error) {
            state.bufferedAmount -= size;
            state.added -= size;
            throw error;
        }
    };

    rtc.createChannel = (connection, channels, label, options) => {
        const init = rtc.dictionary(options, 'RTCDataChannelInit');
        const values = {
            label, ordered: init.ordered === undefined || !!init.ordered,
            maxPacketLifeTime: init.maxPacketLifeTime == null ? null
                : short(init.maxPacketLifeTime, 'maxPacketLifeTime'),
            maxRetransmits: init.maxRetransmits == null ? null : short(init.maxRetransmits, 'maxRetransmits'),
            protocol: String(init.protocol ?? ''), negotiated: !!init.negotiated,
            id: init.id == null ? null : short(init.id, 'id')
        };
        if (encoder.encode(label).length > MAX_NAME_BYTES || encoder.encode(values.protocol).length > MAX_NAME_BYTES)
            throw new TypeError('The label or protocol is too long');
        if (values.maxPacketLifeTime !== null && values.maxRetransmits !== null)
            throw new TypeError('maxPacketLifeTime and maxRetransmits exclude each other');
        if (values.negotiated && values.id === null) throw new TypeError('A negotiated channel needs an id');
        if (!values.negotiated) values.id = null;
        if (values.id > 65534) throw new TypeError('The id is too large');
        const number = connection.call('createChannel', { ...values, negotiated: values.id });
        const channel = new RTCDataChannel(token, connection, number, values);
        channels.set(number, channel);
        return channel;
    };

    // Runs as soon as the host reports, before the event waits for its turn.
    rtc.noteChannel = (channels, event) => {
        if (event.type !== 'buffered') return;
        const channel = channels.get(event.channel);
        if (!channel) return;
        const state = slot(channel);
        event.drained = state.known + state.added - event.amount;
        state.known = event.amount;
        state.added = 0;
    };

    rtc.channelEvent = (target, connection, channels, event) => {
        if (event.type === 'channel') {
            const { label, protocol, ordered, maxPacketLifeTime, maxRetransmits } = event;
            const channel = new RTCDataChannel(token, connection, event.channel,
                { label, protocol, ordered, maxPacketLifeTime, maxRetransmits, negotiated: false });
            channels.set(event.channel, channel);
            slot(channel).announced = target;
            return;
        }
        const channel = channels.get(event.channel);
        if (!channel) return;
        const state = slot(channel);
        if (event.type === 'open') {
            if (state.readyState !== 'connecting') return;
            state.id = event.stream;
            state.readyState = 'open';
            // A page sees a channel of the other side when it can already use it.
            if (state.announced) {
                fire(state.announced, new RTCDataChannelEvent('datachannel', { channel }));
                state.announced = null;
            }
            fire(channel, new Event('open'));
        } else if (event.type === 'message') {
            if (state.readyState !== 'open' && state.readyState !== 'closing') return;
            let data = event.text;
            if (event.bytes) {
                data = event.data.buffer;
                if (state.binaryType === 'blob') data = new Blob([data]);
            }
            fire(channel, new MessageEvent('message', { data, origin: '' }));
        } else if (event.type === 'buffered') {
            const before = state.bufferedAmount;
            state.bufferedAmount = Math.max(0, before - (event.drained ?? 0));
            if (before > state.bufferedAmountLowThreshold && state.bufferedAmount <= state.bufferedAmountLowThreshold)
                fire(channel, new Event('bufferedamountlow'));
        } else if (event.type === 'close') {
            channels.delete(event.channel);
            if (state.readyState === 'open') {
                state.readyState = 'closing';
                fire(channel, new Event('closing'));
            }
            state.readyState = 'closed';
            fire(channel, new Event('close'));
        }
    };
    rtc.closeChannels = channels => {
        for (const channel of channels.values()) slot(channel).readyState = 'closed';
        channels.clear();
    };
})();
