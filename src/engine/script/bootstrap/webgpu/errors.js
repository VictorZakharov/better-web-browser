    // https://gpuweb.github.io/gpuweb/#errors-and-debugging
    const gpuErrorPrototype = gpuInterface('GPUError');
    gpuDefine(gpuErrorPrototype, 'message', {enumerable:true, configurable:true, get() {
        const record = gpuObject(this) ? gpuRecords.get(this) : undefined;
        if (!record?.error) gpuFail('Value is not a GPUError');
        return record.message;
    }});
    const gpuErrorTypes = {validation:'GPUValidationError', 'out-of-memory':'GPUOutOfMemoryError',
        internal:'GPUInternalError'};
    for (const type of ['GPUValidationError', 'GPUOutOfMemoryError', 'GPUInternalError']) {
        const constructor = {[type]: function(message) {
            if (!new.target) gpuFail(`${type} requires new`);
            if (arguments.length < 1) gpuFail(`${type} requires a message`);
            const error = gpuCreate(new.target.prototype);
            gpuRecords.set(error, {type, error:true, message:`${message}`});
            return error;
        }}[type];
        gpuInstallInterface(type, constructor, gpuInterfaces.GPUError);
    }
    const gpuError = value => new gpuInterfaces[gpuErrorTypes[value.type]](value.message);

    const gpuPipelineReason = gpuEnum('GPUPipelineErrorReason', ['validation', 'internal']);
    const gpuPipelineErrorInit = gpuDictionary('GPUPipelineErrorInit', [['reason', gpuPipelineReason, gpuRequired]]);
    const GPUPipelineError = function GPUPipelineError(message = '', options) {
        if (!new.target) gpuFail('GPUPipelineError requires new');
        const reason = gpuPipelineErrorInit(options).reason;
        const error = Reflect.construct(GpuDOMException, [message, 'GPUPipelineError'], new.target);
        gpuRecords.set(error, {type:'GPUPipelineError', reason});
        return error;
    };
    gpuDefine(GPUPipelineError, 'length', {value:0, configurable:true});
    gpuInstallInterface('GPUPipelineError', GPUPipelineError, GpuDOMException);
    gpuGetters(GPUPipelineError.prototype, 'GPUPipelineError', ['reason']);
    const gpuPipelineError = (message, reason) => new GPUPipelineError(message, {reason});

    const gpuLostPrototype = gpuInterface('GPUDeviceLostInfo');
    gpuGetters(gpuLostPrototype, 'GPUDeviceLostInfo', ['reason', 'message']);

    const gpuEventErrors = webGlPrivateBrands();
    class GPUUncapturedErrorEvent extends Event {
        constructor(type, init) {
            if (arguments.length < 2) gpuFail('GPUUncapturedErrorEvent requires a type and an init dictionary');
            const error = gpuObject(init) ? init.error : undefined;
            if (!gpuObject(error) || !gpuRecords.get(error)?.error)
                gpuFail('GPUUncapturedErrorEventInit.error is not a GPUError');
            super(type, init);
            gpuEventErrors.set(this, error);
        }
        get error() { return gpuEventErrors.get(this) ?? gpuFail('Illegal GPUUncapturedErrorEvent receiver'); }
    }
    gpuDefine(GPUUncapturedErrorEvent.prototype, 'error', {enumerable:true});
    gpuDefine(GPUUncapturedErrorEvent.prototype, Symbol.toStringTag, {value:'GPUUncapturedErrorEvent', configurable:true});
    gpuInterfaces.GPUUncapturedErrorEvent = GPUUncapturedErrorEvent;
