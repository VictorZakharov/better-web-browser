    // https://gpuweb.github.io/gpuweb/#gpudevice
    const gpuDevicePrototype = gpuInterface('GPUDevice', EventTarget);
    const gpuAddListener = EventTarget.prototype.addEventListener;
    const gpuDispatch = EventTarget.prototype.dispatchEvent;
    // Events and loss name a device by identity. Children hold their device, so
    // an entry disappears only when no author object can observe the device.
    const gpuDevices = new GpuMap();
    const gpuDeref = Function.prototype.call.bind(WeakRef.prototype.deref);
    const gpuDeviceOf = id => {
        const reference = gpuMapGet(gpuDevices, id);
        const wrapper = reference && gpuDeref(reference);
        if (reference && !wrapper) gpuMapDelete(gpuDevices, id);
        return wrapper;
    };
    const gpuCreateDevice = (id, descriptor, adapter, value) => {
        // EventTarget keeps its listeners outside the object in both realms.
        const record = {id, label:descriptor.label, featureNames:new Set(value.features),
            features:gpuFeatureSet(value.features), limits:gpuLimits(value.limits), limitValues:value.limits,
            adapterInfo:gpuWrap('GPUAdapterInfo', {values:adapter.infoValues}), handler:null, handling:false,
            lostReason:null};
        record.lost = new GpuPromise(resolve => { record.resolveLost = resolve; });
        const wrapper = gpuWrap('GPUDevice', record);
        record.wrapper = wrapper;
        record.queue = gpuWrap('GPUQueue', {device:record, label:descriptor.defaultQueue.label});
        gpuMapSet(gpuDevices, id, new WeakRef(wrapper));
        return wrapper;
    };
    gpuLabel(gpuDevicePrototype, 'GPUDevice');
    gpuGetters(gpuDevicePrototype, 'GPUDevice', ['features', 'limits', 'adapterInfo', 'queue']);
    gpuDefine(gpuDevicePrototype, 'lost', {enumerable:true, configurable:true, get() {
        try { return gpuRecord(this, 'GPUDevice').lost; } catch (error) { return gpuReject(error); }
    }});
    gpuMethod(gpuDevicePrototype, 'GPUDevice', 'destroy', 0, device => {
        gpuUnmapDevice(device);
        gpuPost({op:'destroyDevice', device:device.id});
    });
    const gpuLost = (id, reason, message) => {
        const wrapper = gpuDeviceOf(id);
        if (!wrapper) return;
        const device = gpuRecord(wrapper, 'GPUDevice');
        if (device.lostReason !== null) return;
        device.lostReason = reason;
        device.resolveLost(gpuWrap('GPUDeviceLostInfo', {reason, message}));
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
            if (device.handler === null || device.handling) return;
            // The handler keeps the listener position of its first activation.
            device.handling = true;
            gpuApply(gpuAddListener, this, ['uncapturederror', event => {
                if (typeof device.handler === 'function' && gpuApply(device.handler, device.wrapper, [event]) === false)
                    event.preventDefault();
            }]);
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
