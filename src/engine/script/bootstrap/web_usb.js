// navigator.usb: USB devices that no other program drives.
// https://wicg.github.io/webusb/
(() => {
    'use strict';
    const devices = globalThis.__devices;
    delete globalThis.__devices;
    if (!devices) return;
    const {bytes, dictionary, encode, expose, fail, fire, guard, handlers, integer, listen, readers, slot,
        slots, token, view} = devices;
    const send = action => devices.request('usb', action);
    const known = new Map();
    const MAX_TRANSFER = 4 * 1024 * 1024;

    const choice = (value, allowed, name) => {
        value = String(value);
        if (!allowed.includes(value)) throw new TypeError(`'${value}' is not a valid ${name}`);
        return value;
    };
    const find = (list, test, message) => {
        const item = list.find(test);
        if (!item) throw new RangeError(message);
        return item;
    };

    // The descriptors of a device never change, so its description can be shared by the objects
    // that a page makes of it.
    class USBEndpoint {
        constructor(alternate, endpointNumber, direction) {
            const input = choice(direction, ['in', 'out'], 'USBDirection') === 'in';
            const number = integer(endpointNumber, 255, 'endpointNumber');
            const found = find(slot(alternate).source.endpoints,
                endpoint => endpoint.number === number && endpoint.input === input,
                'The alternate interface has no such endpoint.');
            slots.set(this, {endpointNumber: number, direction: input ? 'in' : 'out',
                type: found.kind, packetSize: found.packetSize});
        }
    }
    readers(USBEndpoint, ['endpointNumber', 'direction', 'type', 'packetSize']);

    class USBAlternateInterface {
        constructor(deviceInterface, alternateSetting) {
            const setting = integer(alternateSetting, 255, 'alternateSetting');
            const source = find(slot(deviceInterface).source.alternates,
                alternate => alternate.setting === setting,
                'The interface has no such alternate setting.');
            slots.set(this, {source, alternateSetting: setting, interfaceClass: source.class,
                interfaceSubclass: source.subclass, interfaceProtocol: source.protocol,
                interfaceName: source.name});
            slot(this).endpoints = Object.freeze(source.endpoints.map(endpoint =>
                new USBEndpoint(this, endpoint.number, endpoint.input ? 'in' : 'out')));
        }
    }
    readers(USBAlternateInterface, ['alternateSetting', 'interfaceClass', 'interfaceSubclass',
        'interfaceProtocol', 'interfaceName', 'endpoints']);

    class USBInterface {
        constructor(configuration, interfaceNumber) {
            const number = integer(interfaceNumber, 255, 'interfaceNumber');
            const {device, source: parent} = slot(configuration);
            const source = find(parent.interfaces, item => item.number === number,
                'The configuration has no such interface.');
            slots.set(this, {device, source, interfaceNumber: number, configuration: parent.value});
            slot(this).alternates = Object.freeze(source.alternates.map(alternate =>
                new USBAlternateInterface(this, alternate.setting)));
        }
        get alternate() {
            const {device, interfaceNumber, configuration, alternates} = slot(this);
            const state = slot(device);
            const setting = state.active === configuration
                ? state.settings.get(interfaceNumber) ?? 0 : 0;
            return alternates.find(item => item.alternateSetting === setting) ?? alternates[0];
        }
        get claimed() {
            const {device, interfaceNumber, configuration} = slot(this), state = slot(device);
            return state.active === configuration && state.claimed.has(interfaceNumber);
        }
    }
    readers(USBInterface, ['interfaceNumber', 'alternates']);

    class USBConfiguration {
        constructor(device, configurationValue) {
            const value = integer(configurationValue, 255, 'configurationValue');
            const source = find(slot(device).source.configurations, item => item.value === value,
                'The device has no such configuration.');
            slots.set(this, {device, source, configurationValue: value,
                configurationName: source.name});
            slot(this).interfaces = Object.freeze(source.interfaces.map(item =>
                new USBInterface(this, item.number)));
        }
    }
    readers(USBConfiguration, ['configurationValue', 'configurationName', 'interfaces']);

    const STATUS = ['ok', 'stall', 'babble'];
    const data = value => {
        if (value === undefined || value === null) return null;
        if (!(value instanceof DataView)) throw new TypeError('data must be a DataView');
        return value;
    };
    class USBInTransferResult {
        constructor(status, content) {
            slots.set(this, {status: choice(status, STATUS, 'USBTransferStatus'), data: data(content)});
        }
    }
    readers(USBInTransferResult, ['data', 'status']);
    class USBOutTransferResult {
        constructor(status, bytesWritten = 0) {
            slots.set(this, {status: choice(status, STATUS, 'USBTransferStatus'),
                bytesWritten: Number(bytesWritten) >>> 0});
        }
    }
    readers(USBOutTransferResult, ['bytesWritten', 'status']);
    class USBIsochronousInTransferPacket {
        constructor(status, content) {
            slots.set(this, {status: choice(status, STATUS, 'USBTransferStatus'), data: data(content)});
        }
    }
    readers(USBIsochronousInTransferPacket, ['data', 'status']);
    class USBIsochronousInTransferResult {
        constructor(packets, content) {
            slots.set(this, {packets: Object.freeze([...packets]), data: data(content)});
        }
    }
    readers(USBIsochronousInTransferResult, ['data', 'packets']);
    class USBIsochronousOutTransferPacket {
        constructor(status, bytesWritten = 0) {
            slots.set(this, {status: choice(status, STATUS, 'USBTransferStatus'),
                bytesWritten: Number(bytesWritten) >>> 0});
        }
    }
    readers(USBIsochronousOutTransferPacket, ['bytesWritten', 'status']);
    class USBIsochronousOutTransferResult {
        constructor(packets) { slots.set(this, {packets: Object.freeze([...packets])}); }
    }
    readers(USBIsochronousOutTransferResult, ['packets']);

    const setup = value => {
        value = dictionary(value, 'setup');
        for (const name of ['requestType', 'recipient', 'request', 'value', 'index'])
            if (value[name] === undefined) throw new TypeError(`setup requires ${name}`);
        return {
            requestType: choice(value.requestType, ['standard', 'class', 'vendor'], 'USBRequestType'),
            recipient: choice(value.recipient, ['device', 'interface', 'endpoint', 'other'],
                'USBRecipient'),
            request: integer(value.request, 255, 'request'),
            value: integer(value.value, 65535, 'value'),
            index: integer(value.index, 65535, 'index')
        };
    };
    const received = ({usbIn}) => new USBInTransferResult(usbIn.status, view(usbIn.data));
    const written = ({usbOut}) => new USBOutTransferResult(usbOut.status, usbOut.written);
    const payload = value => {
        value = bytes(value, 'data');
        if (value.length > MAX_TRANSFER)
            fail('The data is larger than one transfer can be.', 'DataError');
        return encode(value);
    };

    class USBDevice {
        constructor(key, source) {
            guard(key);
            const [major, minor, subminor] = version(source.usbVersion);
            const [deviceMajor, deviceMinor, deviceSubminor] = version(source.deviceVersion);
            slots.set(this, {
                source, handle: source.handle, opened: false, present: true, busy: false,
                active: source.active, claimed: new Set(), settings: new Map(),
                usbVersionMajor: major, usbVersionMinor: minor, usbVersionSubminor: subminor,
                deviceClass: source.class, deviceSubclass: source.subclass,
                deviceProtocol: source.protocol, vendorId: source.vendorId,
                productId: source.productId, deviceVersionMajor: deviceMajor,
                deviceVersionMinor: deviceMinor, deviceVersionSubminor: deviceSubminor,
                manufacturerName: source.manufacturerName, productName: source.productName,
                serialNumber: source.serialNumber
            });
            slot(this).configurations = Object.freeze(source.configurations.map(item =>
                new USBConfiguration(this, item.value)));
        }
        get configuration() {
            const {configurations, active} = slot(this);
            return configurations.find(item => item.configurationValue === active) ?? null;
        }
        async open() {
            await change(this, {kind: 'open'}, false, state => { state.opened = true; });
        }
        async close() {
            if (slot(this).opened) await change(this, {kind: 'close'}, true, shut);
        }
        async forget() {
            const {handle} = slot(this);
            await send({kind: 'forget', device: handle});
            known.delete(handle);
            shut(slot(this));
            slot(this).present = false;
        }
        async reset() { await change(this, {kind: 'reset'}, true, () => {}); }
        async selectConfiguration(configurationValue) {
            const value = integer(configurationValue, 255, 'configurationValue');
            await change(this, {kind: 'selectConfiguration', value}, true, state => {
                state.active = value;
                state.claimed.clear();
                state.settings.clear();
            });
        }
        async claimInterface(interfaceNumber) {
            const number = integer(interfaceNumber, 255, 'interfaceNumber');
            configured(this);
            await change(this, {kind: 'claim', interface: number}, true,
                state => state.claimed.add(number));
        }
        async releaseInterface(interfaceNumber) {
            const number = integer(interfaceNumber, 255, 'interfaceNumber');
            configured(this);
            await change(this, {kind: 'release', interface: number}, true, state => {
                state.claimed.delete(number);
                state.settings.delete(number);
            });
        }
        async selectAlternateInterface(interfaceNumber, alternateSetting) {
            const number = integer(interfaceNumber, 255, 'interfaceNumber');
            const setting = integer(alternateSetting, 255, 'alternateSetting');
            configured(this);
            await change(this, {kind: 'selectAlternate', interface: number, setting}, true,
                state => state.settings.set(number, setting));
        }
        async controlTransferIn(request, length) {
            return received(await transfer(this, {kind: 'controlIn', setup: setup(request),
                length: integer(length, 65535, 'length')}));
        }
        async controlTransferOut(request, content) {
            const value = content === undefined ? new Uint8Array(0) : bytes(content, 'data');
            if (value.length > 65535)
                fail('The data is larger than one control transfer can be.', 'DataError');
            return written(await transfer(this,
                {kind: 'controlOut', setup: setup(request), data: encode(value)}));
        }
        async clearHalt(direction, endpointNumber) {
            const input = choice(direction, ['in', 'out'], 'USBDirection') === 'in';
            await transfer(this, {kind: 'clearHalt', endpoint: endpoint(endpointNumber), input});
        }
        async transferIn(endpointNumber, length) {
            const number = endpoint(endpointNumber);
            length = integer(length, 0xffffffff, 'length');
            if (length > MAX_TRANSFER)
                fail('The length is larger than one transfer can be.', 'DataError');
            return received(await transfer(this, {kind: 'transferIn', endpoint: number, length}));
        }
        async transferOut(endpointNumber, content) {
            return written(await transfer(this, {kind: 'transferOut',
                endpoint: endpoint(endpointNumber), data: payload(content)}));
        }
        // Transfers with a reserved rhythm, as cameras and sound cards use, are not supported yet.
        async isochronousTransferIn(endpointNumber) { return isochronous(this, endpointNumber); }
        async isochronousTransferOut(endpointNumber) { return isochronous(this, endpointNumber); }
    }
    readers(USBDevice, ['usbVersionMajor', 'usbVersionMinor', 'usbVersionSubminor', 'deviceClass',
        'deviceSubclass', 'deviceProtocol', 'vendorId', 'productId', 'deviceVersionMajor',
        'deviceVersionMinor', 'deviceVersionSubminor', 'manufacturerName', 'productName',
        'serialNumber', 'configurations', 'opened']);

    // 0x0210 is version 2.1.0: each part is a binary-coded number.
    const version = value => [(value >> 12 & 15) * 10 + (value >> 8 & 15), value >> 4 & 15, value & 15];
    const endpoint = value => {
        const number = integer(value, 255, 'endpointNumber');
        if (number < 1 || number > 15)
            fail('The specified endpoint number is out of range.', 'IndexSizeError');
        return number;
    };
    const shut = state => {
        state.opened = false;
        state.claimed.clear();
        state.settings.clear();
    };
    const usable = (device, opened) => {
        const state = slot(device);
        if (!state.present) fail('The device was disconnected.', 'NotFoundError');
        if (state.busy)
            fail('An operation that changes the device state is in progress.', 'InvalidStateError');
        if (opened && !state.opened) fail('The device must be opened first.', 'InvalidStateError');
        return state;
    };
    const configured = device => {
        if (usable(device, true).active === null)
            fail('The device must have a configuration selected.', 'InvalidStateError');
    };
    // Only one operation at a time may change the state of a device.
    const change = async (device, action, opened, apply) => {
        const state = usable(device, opened);
        state.busy = true;
        try {
            await send({device: state.handle, ...action});
        } finally {
            state.busy = false;
        }
        if (!state.present) fail('The device was disconnected.', 'NotFoundError');
        apply(state);
    };
    const transfer = (device, action) =>
        send({device: usable(device, true).handle, ...action});
    const isochronous = (device, endpointNumber) => {
        endpoint(endpointNumber);
        usable(device, true);
        fail('Isochronous transfers are not supported.', 'NotSupportedError');
    };

    class USBConnectionEvent extends Event {
        constructor(type, init) {
            super(type, init);
            const {device} = dictionary(init, 'USBConnectionEventInit');
            if (!(device instanceof USBDevice)) throw new TypeError('device must be a USBDevice');
            slots.set(this, {device});
        }
    }
    readers(USBConnectionEvent, ['device']);

    const deviceFor = source => {
        let device = known.get(source.handle);
        if (!device || !slot(device).present)
            known.set(source.handle, device = new USBDevice(token, source));
        return device;
    };
    const filter = entry => {
        entry = dictionary(entry, 'filter');
        const number = (name, maximum) =>
            entry[name] === undefined ? null : integer(entry[name], maximum, name);
        const result = {
            vendorId: number('vendorId', 65535), productId: number('productId', 65535),
            classCode: number('classCode', 255), subclassCode: number('subclassCode', 255),
            protocolCode: number('protocolCode', 255),
            serialNumber: entry.serialNumber === undefined ? null : String(entry.serialNumber)
        };
        for (const [narrow, wide] of [['productId', 'vendorId'], ['subclassCode', 'classCode'],
            ['protocolCode', 'subclassCode']])
            if (result[narrow] !== null && result[wide] === null)
                throw new TypeError(`A filter containing a ${narrow} must also contain a ${wide}.`);
        return result;
    };
    const filters = (value, name) => {
        if (typeof value !== 'object' || value === null || !value[Symbol.iterator])
            throw new TypeError(`${name} must be a sequence`);
        return [...value].map(filter);
    };
    class USB extends EventTarget {
        constructor(key) {
            super();
            guard(key);
        }
        async getDevices() {
            slot(this);
            return (await send({kind: 'devices'})).usbDevices.map(deviceFor);
        }
        async requestDevice(options) {
            slot(this);
            options = dictionary(options, 'options');
            if (options.filters === undefined) throw new TypeError('options requires filters');
            const action = {
                kind: 'requestDevice',
                filters: filters(options.filters, 'filters'),
                exclusions: filters(options.exclusionFilters ?? [], 'exclusionFilters')
            };
            return deviceFor((await send(action)).usbDevices[0]);
        }
    }
    handlers(USB, ['connect', 'disconnect']);

    const usb = new USB(token);
    slots.set(usb, {});
    const report = (type, device) => fire(usb, new USBConnectionEvent(type, {device}));
    listen('usbConnected', event => report('connect', deviceFor(event.device)));
    listen('usbDisconnected', event => {
        const device = known.get(event.device);
        if (!device) return;
        const state = slot(device);
        shut(state);
        state.present = false;
        known.delete(event.device);
        report('disconnect', device);
    });
    expose(USB, USBAlternateInterface, USBConfiguration, USBConnectionEvent, USBDevice,
        USBEndpoint, USBInTransferResult, USBInterface, USBIsochronousInTransferPacket,
        USBIsochronousInTransferResult, USBIsochronousOutTransferPacket,
        USBIsochronousOutTransferResult, USBOutTransferResult);
    Object.defineProperty(navigator, 'usb',
        {configurable: true, enumerable: true, get: () => usb});
})();
