    // https://gpuweb.github.io/gpuweb/#gpudevice
    const gpuDevicePrototype = gpuInterface('GPUDevice', EventTarget);
    const gpuAddListener = EventTarget.prototype.addEventListener;
    const gpuRemoveListener = EventTarget.prototype.removeEventListener;
    const gpuDispatch = EventTarget.prototype.dispatchEvent;
    // Events and loss name a device by identity. Children hold their device, so
    // an entry disappears only when no author object can observe the device.
    // A page may keep only the `lost` promise, so the entry holds its resolver.
    const gpuDevices = new GpuMap();
    const gpuDeref = Function.prototype.call.bind(WeakRef.prototype.deref);
    const gpuDeviceOf = id => {
        const entry = gpuMapGet(gpuDevices, id);
        return entry && gpuDeref(entry.reference);
    };
    // Loss follows destroy() even when the device was collected in between.
    const gpuDeviceCollected = id => {
        const entry = gpuMapGet(gpuDevices, id);
        if (entry && (entry.lost || !entry.destroyed)) gpuMapDelete(gpuDevices, id);
    };
    const gpuCreateDevice = (id, descriptor, adapter, value) => {
        // EventTarget keeps its listeners outside the object in both realms.
        const record = {id, label:descriptor.label, featureNames:new Set(value.features),
            features:gpuFeatureSet(value.features), limits:gpuLimits(value.limits), limitValues:value.limits,
            adapterInfo:gpuWrap('GPUAdapterInfo', {values:adapter.infoValues}), handler:null,
            listener:null};
        const entry = {destroyed:false};
        record.lost = new GpuPromise(resolve => { entry.resolveLost = resolve; });
        const wrapper = gpuWrap('GPUDevice', record);
        record.wrapper = wrapper;
        record.queue = gpuWrap('GPUQueue', {device:record, label:descriptor.defaultQueue.label});
        entry.reference = new WeakRef(wrapper);
        gpuMapSet(gpuDevices, id, entry);
        return wrapper;
    };
    gpuLabel(gpuDevicePrototype, 'GPUDevice');
    gpuGetters(gpuDevicePrototype, 'GPUDevice', ['features', 'limits', 'adapterInfo', 'queue']);
    gpuDefine(gpuDevicePrototype, 'lost', {enumerable:true, configurable:true, get() {
        try { return gpuRecord(this, 'GPUDevice').lost; } catch (error) { return gpuReject(error); }
    }});
    gpuMethod(gpuDevicePrototype, 'GPUDevice', 'destroy', 0, device => {
        gpuUnmapDevice(device);
        const entry = gpuMapGet(gpuDevices, device.id);
        if (entry) entry.destroyed = true;
        gpuPost({op:'destroyDevice', device:device.id});
    });
    const gpuLost = (id, reason, message) => {
        const entry = gpuMapGet(gpuDevices, id);
        if (!entry || entry.lost) return;
        entry.lost = true;
        if (!gpuDeref(entry.reference)) gpuMapDelete(gpuDevices, id);
        entry.resolveLost(gpuWrap('GPUDeviceLostInfo', {reason, message}));
    };

    /// Report an error only the bindings can see into the device's scopes.
    const gpuReport = (device, message) => gpuPost({op:'reportError', device:device.id, message});
    /// A `feature`-gated format is a TypeError, not a validation error.
    const gpuCheckFormat = (device, format) => {
        if (format === undefined || format === null) return;
        const feature = gpuFormatFeatures[format];
        if (feature !== undefined && !webGpuSetHas(device.featureNames, feature))
            gpuFail(`Texture format "${format}" requires the "${feature}" feature`);
    };
    const gpuCheckFormats = (device, formats) => {
        for (let index = 0; index < formats.length; index++) gpuCheckFormat(device, formats[index]);
    };

    gpuMethod(gpuDevicePrototype, 'GPUDevice', 'pushErrorScope', 1, (device, filter) =>
        gpuPost({op:'pushErrorScope', device:device.id, filter:gpuErrorFilter(filter, 'filter')}));
    gpuAsyncMethod(gpuDevicePrototype, 'GPUDevice', 'popErrorScope', 0, device =>
        gpuRequest({op:'popErrorScope', device:device.id}, value => value && gpuError(value)));

    const gpuUncaptured = (id, value) => {
        const wrapper = gpuDeviceOf(id);
        const error = gpuError(value);
        const event = wrapper && markTrusted(new GPUUncapturedErrorEvent('uncapturederror', {error, cancelable:true}));
        if (event) gpuApply(gpuDispatch, wrapper, [event]);
        if (!event?.defaultPrevented) host('console', 'error', `WebGPU ${value.type} error: ${value.message}`);
    };
    gpuDefine(gpuDevicePrototype, 'onuncapturederror', {enumerable:true, configurable:true,
        get() { return gpuRecord(this, 'GPUDevice').handler; },
        set(value) {
            const device = gpuRecord(this, 'GPUDevice');
            device.handler = gpuObject(value) ? value : null;
            // The handler keeps its place among the listeners until cleared.
            if (device.handler === null) {
                if (device.listener) gpuApply(gpuRemoveListener, this, ['uncapturederror', device.listener]);
                device.listener = null;
            } else if (!device.listener) {
                device.listener = event => {
                    if (typeof device.handler === 'function' && gpuApply(device.handler, device.wrapper, [event]) === false)
                        event.preventDefault();
                };
                gpuApply(gpuAddListener, this, ['uncapturederror', device.listener]);
            }
        }
    });

    /// Define a synchronous `device.createX(descriptor)`.
    const gpuFactory = (method, type, dictionary, build, required = 1, created = undefined) =>
        gpuMethod(gpuDevicePrototype, 'GPUDevice', method, required, (device, descriptor) => {
            descriptor = dictionary(descriptor);
            const fields = build(device, descriptor);
            const {record, wrapper} = gpuNew(type, device, descriptor.label, fields);
            descriptor.op = method;
            descriptor.device = device.id;
            descriptor.id = record.id;
            gpuPost(descriptor);
            if (created) created(record);
            return wrapper;
        });
