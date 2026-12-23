    // Interface objects, private records and the message channel to the owner.
    //
    // JavaScript allocates every identity, so creating or using an object posts
    // a message and returns at once. Only promises wait for the owner's reply.
    const gpuRecords = webGlPrivateBrands();
    const gpuInterfaces = gpuCreate(null);
    const gpuToken = Symbol('WebGPU');
    let gpuNextId = 1;
    const gpuId = () => gpuNextId++;

    const gpuInterface = (name, parent = null) => {
        const constructor = {[name]: function() { throw new GpuTypeError('Illegal constructor'); }}[name];
        gpuDefine(constructor, 'length', {value:0, configurable:true});
        gpuInstallInterface(name, constructor, parent);
        return constructor.prototype;
    };
    const gpuInstallInterface = (name, constructor, parent) => {
        if (parent) {
            Object.setPrototypeOf(constructor, parent);
            Object.setPrototypeOf(constructor.prototype, parent.prototype);
        }
        gpuDefine(constructor, 'prototype', {writable:false});
        gpuDefine(constructor.prototype, 'constructor', {enumerable:false});
        gpuDefine(constructor.prototype, Symbol.toStringTag, {value:name, configurable:true});
        gpuInterfaces[name] = constructor;
    };
    /// The private record behind an author value, or a TypeError.
    const gpuRecord = (value, name) => {
        const record = gpuObject(value) ? gpuRecords.get(value) : undefined;
        if (!record || record.type !== name) gpuFail(`Value is not a ${name}`);
        return record;
    };
    const gpuIs = (value, name) => gpuObject(value) && gpuRecords.get(value)?.type === name;

    const gpuMethod = (prototype, type, name, required, implementation) => {
        const method = {[name](...args) {
            const record = gpuRecord(this, type);
            if (args.length < required) gpuFail(`${type}.${name} requires ${required} arguments`);
            return implementation(record, ...args);
        }}[name];
        gpuDefineMethod(prototype, name, required, method);
    };
    const gpuDefineMethod = (prototype, name, required, method) => {
        gpuDefine(method, 'length', {value:required, configurable:true});
        gpuDefine(prototype, name, {value:method, writable:true, enumerable:true, configurable:true});
    };
    /// Promise-returning operations report every failure as a rejection.
    const gpuAsyncMethod = (prototype, type, name, required, implementation) => {
        const method = {[name](...args) {
            try {
                const record = gpuRecord(this, type);
                if (args.length < required) gpuFail(`${type}.${name} requires ${required} arguments`);
                return implementation(record, ...args);
            } catch (error) { return gpuReject(error); }
        }}[name];
        gpuDefineMethod(prototype, name, required, method);
    };
    const gpuGetter = (prototype, type, name, read, write = undefined) => {
        const accessor = Object.getOwnPropertyDescriptor({
            get [name]() { return read(gpuRecord(this, type)); },
            set [name](value) { write(gpuRecord(this, type), value); }
        }, name);
        gpuDefine(prototype, name, {get:accessor.get, set:write && accessor.set, enumerable:true, configurable:true});
    };
    const gpuGetters = (prototype, type, names) => {
        for (const name of names) gpuGetter(prototype, type, name, record => record[name]);
    };
    /// GPUObjectBase. Labels are for diagnostics; later changes stay local.
    const gpuLabel = (prototype, type) => gpuGetter(prototype, type, 'label', record => record.label,
        (record, value) => { record.label = gpuUsv(value); });

    const gpuPost = (message, bytes = null) => gpuPostText(gpuStringify(message), bytes);
    const gpuPostText = (text, bytes) => {
        if (bytes === null) host('webGpuPost', text);
        else host('webGpuPost', text, bytes);
        gpuWatch();
    };

    // Dropped wrappers release their native objects in batches. A native object
    // keeps everything it references alive, so only the wrapper matters here.
    let gpuReleased = [];
    const gpuFlushReleased = () => {
        if (gpuReleased.length === 0) return;
        const ids = gpuReleased;
        gpuReleased = [];
        host('webGpuPost', gpuStringify({op:'release', ids}));
    };
    const gpuFinalizers = new FinalizationRegistry(id => {
        gpuPush(gpuReleased, id);
        gpuDeviceCollected(id);
        gpuSchedulePoll();
    });
    const gpuRegisterFinalizer = Function.prototype.call.bind(FinalizationRegistry.prototype.register);

    /// Wrap a record; `id` makes the wrapper own that native object.
    const gpuWrap = (type, record) => {
        const wrapper = gpuCreate(gpuInterfaces[type].prototype);
        record.type = type;
        gpuRecords.set(wrapper, record);
        if (record.id !== undefined) gpuRegisterFinalizer(gpuFinalizers, wrapper, record.id);
        return wrapper;
    };
    const gpuNew = (type, device, label, fields = {}) => {
        const record = {id:gpuId(), device, label};
        const names = gpuOwnKeys(fields);
        for (let index = 0; index < names.length; index++) record[names[index]] = fields[names[index]];
        return {record, wrapper:gpuWrap(type, record)};
    };

    // Encoders name objects long before their packet is posted, so they keep
    // the wrappers alive until then. `null` means messages are sent at once.
    let gpuRetained = null;
    const gpuReference = type => value => {
        const record = gpuRecord(value, type);
        if (gpuRetained !== null) gpuRetain(gpuRetained, value);
        return record.id;
    };
    const gpuTextureOrView = value => gpuReference(gpuIs(value, 'GPUTexture') ? 'GPUTexture' : 'GPUTextureView')(value);

    // Promises waiting for the owner, settled in the order it reports them.
    const gpuRequests = new GpuMap();
    let gpuRequestCount = 0;
    const gpuRequest = (message, settle, bytes = null) => new GpuPromise((resolve, reject) => {
        const request = gpuId();
        message.request = request;
        gpuMapSet(gpuRequests, request, {
            resolve(value, bytes) {
                try { resolve(settle ? settle(value, bytes) : value); } catch (error) { reject(error); }
            }, reject
        });
        gpuRequestCount++;
        gpuPost(message, bytes);
    });
    /// Reject a request early; its later native reply is ignored.
    const gpuAbandon = (request, error) => {
        const entry = gpuMapGet(gpuRequests, request);
        if (!entry) return;
        gpuMapDelete(gpuRequests, request);
        gpuRequestCount--;
        entry.reject(error);
    };

    // The owner has no route into this event loop, so a task polls its mailbox:
    // quickly while a promise is outstanding, slowly for errors and device loss.
    let gpuPolling = false, gpuIdlePolls = 0;
    const gpuPollDelay = () => {
        if (gpuRequestCount !== 0) return gpuIdlePolls < 16 ? 1 : 4;
        return gpuIdlePolls < 4 ? 4 : gpuIdlePolls < 16 ? 50 : 1000;
    };
    const gpuWatch = () => {
        gpuIdlePolls = 0;
        gpuSchedulePoll();
    };
    let gpuPollTask = 0, gpuPollGeneration = 0;
    const gpuSchedulePoll = () => {
        const delay = gpuPollDelay();
        // A slow idle poll must not delay a promise requested after it.
        if (gpuPolling && gpuPollTask <= delay) return;
        gpuPolling = true;
        gpuPollTask = delay;
        const generation = ++gpuPollGeneration;
        queueWebGpuTask(() => { if (generation === gpuPollGeneration) gpuPoll(); }, delay);
    };
    const gpuPoll = () => {
        gpuPolling = false;
        const events = host('webGpuDrain');
        gpuIdlePolls = events && events.length ? 0 : gpuIdlePolls + 1;
        gpuFlushReleased();
        // Re-arm first: a throwing author listener must not stop later events.
        if (gpuRequestCount !== 0 || gpuMapSize(gpuDevices) !== 0) gpuSchedulePoll();
        if (!events) return;
        for (let index = 0; index < events.length; index += 2)
            gpuDeliver(gpuParse(events[index]), events[index + 1]);
    };
    const gpuDeliver = (event, bytes) => {
        if (event.event === 'resolve' || event.event === 'reject') {
            const entry = gpuMapGet(gpuRequests, event.request);
            if (!entry) return;
            gpuMapDelete(gpuRequests, event.request);
            gpuRequestCount--;
            if (event.event === 'resolve') entry.resolve(event.value, bytes);
            else entry.reject(gpuFailure(event.name, event.message));
        } else if (event.event === 'error') gpuUncaptured(event.device, event.error);
        else if (event.event === 'lost') gpuLost(event.device, event.reason, event.message);
        else host('console', 'error', `WebGPU: ${event.message}`);
    };
    const gpuFailure = (name, message) => {
        if (name === 'TypeError') return new GpuTypeError(message);
        if (name === 'GPUPipelineError:validation') return gpuPipelineError(message, 'validation');
        if (name === 'GPUPipelineError:internal') return gpuPipelineError(message, 'internal');
        return new GpuDOMException(message, name);
    };
