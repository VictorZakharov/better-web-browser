// navigator.bluetooth: finding, connecting to and talking with Bluetooth Low Energy devices.
// https://webbluetoothcg.github.io/web-bluetooth/
(() => {
    'use strict';
    const {uuids, BluetoothUUID} = globalThis.__bluetoothUuids;
    delete globalThis.__bluetoothUuids;
    const devices = globalThis.__devices;
    if (!devices) return;
    const {bytes, dictionary, encode, expose, fail, fire, guard, handlers, integer, listen, readers, slot,
        slots, token, view} = devices;
    const send = action => devices.request('bluetooth', action);
    // Devices by their number, and the characteristics that notify. Each device numbers its own.
    const known = new Map(), subscribed = new Map();
    const notifier = (device, characteristic) => `${device}/${characteristic}`;
    const DISCONNECTED =
        'GATT Server is disconnected. Cannot perform GATT operations. (Re)connect first with `device.gatt.connect`.';

    const PROPERTIES = ['broadcast', 'read', 'writeWithoutResponse', 'write', 'notify', 'indicate',
        'authenticatedSignedWrites', 'reliableWrite', 'writableAuxiliaries'];
    class BluetoothCharacteristicProperties {
        constructor(key, bits) {
            guard(key);
            slots.set(this, Object.fromEntries(
                PROPERTIES.map((name, index) => [name, (bits & 1 << index) !== 0])));
        }
    }
    readers(BluetoothCharacteristicProperties, PROPERTIES);

    class BluetoothDevice extends EventTarget {
        constructor(key, info) {
            super();
            guard(key);
            slots.set(this, {id: info.id, name: info.name ?? undefined, handle: info.handle,
                gatt: null, connected: false, epoch: 0, attempt: 0});
            slot(this).gatt = new BluetoothRemoteGATTServer(token, this);
        }
        async forget() {
            const {handle} = slot(this);
            await send({kind: 'forget', device: handle});
            known.delete(handle);
            lose(this, true);
        }
    }
    readers(BluetoothDevice, ['id', 'name', 'gatt']);
    handlers(BluetoothDevice, ['gattserverdisconnected']);

    const lose = (device, tell) => {
        const state = slot(device);
        if (!state.connected) return;
        state.connected = false;
        state.epoch++;
        for (const [key, characteristic] of subscribed)
            if (slot(characteristic).device === device) subscribed.delete(key);
        if (tell) fire(device, new Event('gattserverdisconnected', {bubbles: true}));
    };
    const deviceFor = info => {
        let device = known.get(info.handle);
        if (!device) known.set(info.handle, device = new BluetoothDevice(token, info));
        else if (info.name) slot(device).name = info.name;
        return device;
    };
    // Runs one operation, and lets nothing through that belongs to an earlier connection.
    const operate = async (device, epoch, action) => {
        const state = slot(device);
        if (!state.connected) fail(DISCONNECTED, 'NetworkError');
        if (state.epoch !== epoch)
            fail('The object is no longer valid. Remember to retrieve it again after reconnecting.',
                'InvalidStateError');
        const value = await send({device: state.handle, ...action});
        if (!state.connected || state.epoch !== epoch) fail(DISCONNECTED, 'NetworkError');
        return value;
    };
    const attributes = async (device, epoch, action, Interface, owner, one) => {
        const {attributes: found} = await operate(device, epoch, action);
        const objects = found.map(attribute =>
            new Interface(token, {device, epoch, owner, attribute}));
        return one ? objects[0] : objects;
    };

    class BluetoothRemoteGATTServer {
        constructor(key, device) {
            guard(key);
            slots.set(this, {device});
        }
        get connected() { return slot(slot(this).device).connected; }
        async connect() {
            const {device} = slot(this), state = slot(device);
            const attempt = state.attempt;
            await send({kind: 'connect', device: state.handle});
            if (state.attempt !== attempt) fail('The connection attempt was cancelled.', 'AbortError');
            state.connected = true;
            return this;
        }
        disconnect() {
            const {device} = slot(this), state = slot(device);
            // This also ends an attempt that is still under way.
            state.attempt++;
            send({kind: 'disconnect', device: state.handle}).catch(() => {});
            lose(device, true);
        }
        async getPrimaryService(service) {
            return services(this, uuids.service(service), true);
        }
        async getPrimaryServices(service) {
            return services(this, service === undefined ? null : uuids.service(service), false);
        }
    }
    readers(BluetoothRemoteGATTServer, ['device']);
    const services = (server, uuid, one) => {
        const {device} = slot(server);
        return attributes(device, slot(device).epoch, {kind: 'services', uuid},
            BluetoothRemoteGATTService, server, one);
    };

    class BluetoothRemoteGATTService extends EventTarget {
        constructor(key, {device, epoch, attribute}) {
            super();
            guard(key);
            slots.set(this, {device, epoch, handle: attribute.handle, uuid: attribute.uuid,
                isPrimary: true});
        }
        async getCharacteristic(characteristic) {
            return characteristics(this, uuids.characteristic(characteristic), true);
        }
        async getCharacteristics(characteristic) {
            return characteristics(this,
                characteristic === undefined ? null : uuids.characteristic(characteristic), false);
        }
    }
    readers(BluetoothRemoteGATTService, ['device', 'uuid', 'isPrimary']);
    const characteristics = (service, uuid, one) => {
        const {device, epoch, handle} = slot(service);
        return attributes(device, epoch, {kind: 'characteristics', service: handle, uuid},
            BluetoothRemoteGATTCharacteristic, service, one);
    };

    const read = async object => {
        const {device, epoch, handle} = slot(object);
        const value = view((await operate(device, epoch, {kind: 'read', attribute: handle})).bytes);
        slot(object).value = value;
        return value;
    };
    const write = async (object, data, response) => {
        data = bytes(data, 'value');
        if (data.length > 512)
            fail("Value can't exceed 512 bytes.", 'InvalidModificationError');
        const {device, epoch, handle} = slot(object);
        await operate(device, epoch,
            {kind: 'write', attribute: handle, value: encode(data), response});
        slot(object).value = new DataView(data.buffer);
    };

    class BluetoothRemoteGATTCharacteristic extends EventTarget {
        constructor(key, {device, epoch, owner, attribute}) {
            super();
            guard(key);
            slots.set(this, {device, epoch, service: owner, handle: attribute.handle,
                uuid: attribute.uuid, value: null,
                properties: new BluetoothCharacteristicProperties(token, attribute.properties)});
        }
        async getDescriptor(descriptor) {
            return descriptors(this, uuids.descriptor(descriptor), true);
        }
        async getDescriptors(descriptor) {
            return descriptors(this, descriptor === undefined ? null : uuids.descriptor(descriptor), false);
        }
        async readValue() {
            const value = await read(this);
            fire(this, new Event('characteristicvaluechanged', {bubbles: true}));
            return value;
        }
        async writeValue(value) { return write(this, value, null); }
        async writeValueWithResponse(value) { return write(this, value, true); }
        async writeValueWithoutResponse(value) { return write(this, value, false); }
        async startNotifications() {
            const {device, epoch, handle} = slot(this);
            const key = notifier(slot(device).handle, handle);
            // The device may answer with its first value before it confirms.
            subscribed.set(key, this);
            try {
                await operate(device, epoch,
                    {kind: 'notifications', characteristic: handle, on: true});
            } catch (error) {
                subscribed.delete(key);
                throw error;
            }
            return this;
        }
        async stopNotifications() {
            const {device, epoch, handle} = slot(this);
            const key = notifier(slot(device).handle, handle);
            if (subscribed.has(key))
                await operate(device, epoch,
                    {kind: 'notifications', characteristic: handle, on: false});
            subscribed.delete(key);
            return this;
        }
    }
    readers(BluetoothRemoteGATTCharacteristic, ['service', 'uuid', 'properties', 'value']);
    handlers(BluetoothRemoteGATTCharacteristic, ['characteristicvaluechanged']);
    const descriptors = (characteristic, uuid, one) => {
        const {device, epoch, handle} = slot(characteristic);
        return attributes(device, epoch, {kind: 'descriptors', characteristic: handle, uuid},
            BluetoothRemoteGATTDescriptor, characteristic, one);
    };

    class BluetoothRemoteGATTDescriptor {
        constructor(key, {device, epoch, owner, attribute}) {
            guard(key);
            slots.set(this, {device, epoch, characteristic: owner, handle: attribute.handle,
                uuid: attribute.uuid, value: null});
        }
        async readValue() { return read(this); }
        async writeValue(value) { return write(this, value, null); }
    }
    readers(BluetoothRemoteGATTDescriptor, ['characteristic', 'uuid', 'value']);

    const list = (value, name) => {
        if (typeof value !== 'object' || value === null || !value[Symbol.iterator])
            throw new TypeError(`${name} must be a sequence`);
        return [...value];
    };
    const nonEmpty = (value, name) => {
        value = list(value, name);
        if (!value.length) throw new TypeError(`'${name}', if present, must be non-empty.`);
        return value;
    };
    const manufacturer = entry => {
        entry = dictionary(entry, 'manufacturerData');
        if (entry.companyIdentifier === undefined)
            throw new TypeError('manufacturerData requires companyIdentifier');
        const prefix = entry.dataPrefix === undefined
            ? new Uint8Array(0) : bytes(entry.dataPrefix, 'dataPrefix');
        if (entry.dataPrefix !== undefined && !prefix.length)
            throw new TypeError("'dataPrefix', if present, must be non-empty.");
        const mask = entry.mask === undefined
            ? new Uint8Array(prefix.length).fill(255) : bytes(entry.mask, 'mask');
        if (mask.length !== prefix.length)
            throw new TypeError("'mask' size must be equal to 'dataPrefix' size.");
        return {company: integer(entry.companyIdentifier, 65535, 'companyIdentifier'),
            prefix: encode(prefix), mask: encode(mask)};
    };
    const filter = entry => {
        entry = dictionary(entry, 'filter');
        const {services, name, namePrefix, manufacturerData} = entry;
        if ([services, name, namePrefix, manufacturerData].every(value => value === undefined))
            throw new TypeError("A filter must restrict the devices in some way.");
        if (namePrefix !== undefined && !String(namePrefix))
            throw new TypeError("'namePrefix', if present, must be non-empty.");
        for (const text of [name, namePrefix])
            if (text !== undefined && new TextEncoder().encode(String(text)).length > 248)
                throw new TypeError("A device name can't be longer than 248 bytes.");
        return {
            services: services === undefined ? [] : nonEmpty(services, 'services').map(uuids.service),
            name: name === undefined ? null : String(name),
            namePrefix: namePrefix === undefined ? null : String(namePrefix),
            manufacturers: manufacturerData === undefined
                ? [] : nonEmpty(manufacturerData, 'manufacturerData').map(manufacturer)
        };
    };
    class Bluetooth extends EventTarget {
        constructor(key) {
            super();
            guard(key);
        }
        async getAvailability() {
            return (await send({kind: 'availability'})).available;
        }
        async getDevices() {
            return (await send({kind: 'devices'})).bluetoothDevices.map(deviceFor);
        }
        async requestDevice(options) {
            options = dictionary(options, 'options');
            const {filters, exclusionFilters} = options, acceptAll = !!options.acceptAllDevices;
            if (acceptAll === (filters !== undefined))
                throw new TypeError(
                    "Either 'filters' should be present or 'acceptAllDevices' should be true, but not both.");
            if (exclusionFilters !== undefined && filters === undefined)
                throw new TypeError("'filters' member must be present if 'exclusionFilters' is present.");
            const action = {
                kind: 'requestDevice',
                filters: filters === undefined ? [] : nonEmpty(filters, 'filters').map(filter),
                exclusions: exclusionFilters === undefined
                    ? [] : nonEmpty(exclusionFilters, 'exclusionFilters').map(filter),
                acceptAll,
                optionalServices: list(options.optionalServices ?? [], 'optionalServices')
                    .map(uuids.service)
            };
            return deviceFor((await send(action)).bluetoothDevices[0]);
        }
    }

    listen('bluetoothDisconnected', event => {
        const device = known.get(event.device);
        if (device) lose(device, true);
    });
    listen('bluetoothValue', event => {
        const characteristic = subscribed.get(notifier(event.device, event.characteristic));
        if (!characteristic) return;
        slot(characteristic).value = view(event.value);
        fire(characteristic, new Event('characteristicvaluechanged', {bubbles: true}));
    });
    expose(Bluetooth, BluetoothCharacteristicProperties, BluetoothDevice,
        BluetoothRemoteGATTCharacteristic, BluetoothRemoteGATTDescriptor,
        BluetoothRemoteGATTServer, BluetoothRemoteGATTService, BluetoothUUID);
    const bluetooth = new Bluetooth(token);
    Object.defineProperty(navigator, 'bluetooth',
        {configurable: true, enumerable: true, get: () => bluetooth});
})();
