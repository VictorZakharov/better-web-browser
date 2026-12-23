    // https://gpuweb.github.io/gpuweb/#navigator-gpu
    const gpuSetlike = (name, order) => {
        const prototype = gpuInterface(name);
        const each = Function.prototype.call.bind(Set.prototype.forEach);
        const values = record => record.values;
        gpuGetter(prototype, name, 'size', record => values(record).size);
        gpuMethod(prototype, name, 'has', 1, (record, value) => webGpuSetHas(values(record), `${value}`));
        gpuMethod(prototype, name, 'entries', 0, record => webGpuSetEntries(values(record)));
        gpuMethod(prototype, name, 'values', 0, record => webGpuSetValues(values(record)));
        gpuMethod(prototype, name, 'forEach', 1, function(record, callback, receiver) {
            if (typeof callback !== 'function') gpuFail(`${name}.forEach requires a callback`);
            each(values(record), value => { gpuApply(callback, receiver, [value, value, record.wrapper]); });
        });
        for (const alias of ['keys', Symbol.iterator])
            gpuDefine(prototype, alias, {value:prototype.values, writable:true, enumerable:alias === 'keys', configurable:true});
        return names => {
            const record = {values:new Set(order ? order.filter(value => names.includes(value)) : names)};
            return record.wrapper = gpuWrap(name, record);
        };
    };
    const webGpuSetHas = Function.prototype.call.bind(Set.prototype.has);
    const webGpuSetEntries = Function.prototype.call.bind(Set.prototype.entries);
    const webGpuSetValues = Function.prototype.call.bind(Set.prototype.values);
    const gpuFeatureSet = gpuSetlike('GPUSupportedFeatures', gpuFeatureNames);
    const gpuLanguageFeatures = gpuSetlike('WGSLLanguageFeatures', null);

    const gpuLimitNames = gpuWords(`maxTextureDimension1D maxTextureDimension2D maxTextureDimension3D
        maxTextureArrayLayers maxBindGroups maxBindGroupsPlusVertexBuffers maxImmediateSize
        maxBindingsPerBindGroup maxDynamicUniformBuffersPerPipelineLayout
        maxDynamicStorageBuffersPerPipelineLayout maxSampledTexturesPerShaderStage maxSamplersPerShaderStage
        maxStorageBuffersPerShaderStage maxStorageBuffersInVertexStage maxStorageBuffersInFragmentStage
        maxStorageTexturesPerShaderStage maxStorageTexturesInVertexStage maxStorageTexturesInFragmentStage
        maxUniformBuffersPerShaderStage maxUniformBufferBindingSize maxStorageBufferBindingSize
        minUniformBufferOffsetAlignment minStorageBufferOffsetAlignment maxVertexBuffers maxBufferSize
        maxVertexAttributes maxVertexBufferArrayStride maxInterStageShaderVariables maxColorAttachments
        maxColorAttachmentBytesPerSample maxComputeWorkgroupStorageSize maxComputeInvocationsPerWorkgroup
        maxComputeWorkgroupSizeX maxComputeWorkgroupSizeY maxComputeWorkgroupSizeZ
        maxComputeWorkgroupsPerDimension`);
    const gpuLimitsPrototype = gpuInterface('GPUSupportedLimits');
    for (const name of gpuLimitNames)
        gpuGetter(gpuLimitsPrototype, 'GPUSupportedLimits', name, record => record.values[name]);
    const gpuLimits = values => gpuWrap('GPUSupportedLimits', {values});

    const gpuInfoPrototype = gpuInterface('GPUAdapterInfo');
    for (const name of ['vendor', 'architecture', 'device', 'description', 'subgroupMinSize', 'subgroupMaxSize',
        'isFallbackAdapter']) gpuGetter(gpuInfoPrototype, 'GPUAdapterInfo', name, record => record.values[name]);

    const gpuPrototype = gpuInterface('GPU');
    const gpuAdapterOptions = gpuDictionary('GPURequestAdapterOptions', [
        ['featureLevel', gpuString, 'core'], ['powerPreference', gpuPowerPreference],
        ['forceFallbackAdapter', gpuBoolean, false], ['xrCompatible', gpuBoolean, false]]);
    gpuAsyncMethod(gpuPrototype, 'GPU', 'requestAdapter', 0, (gpu, options) => {
        options = gpuAdapterOptions(options);
        // An unknown feature level, like missing hardware, yields no adapter.
        if (options.featureLevel !== 'core' && options.featureLevel !== 'compatibility')
            return new GpuPromise(resolve => resolve(null));
        const id = gpuId();
        return gpuRequest({op:'requestAdapter', id, powerPreference:options.powerPreference,
            forceFallbackAdapter:options.forceFallbackAdapter}, value => value && gpuWrap('GPUAdapter', {
            id, consumed:false, features:gpuFeatureSet(value.features), featureNames:value.features,
            limits:gpuLimits(value.limits), info:gpuWrap('GPUAdapterInfo', {values:value.info}), infoValues:value.info
        }));
    });
    gpuMethod(gpuPrototype, 'GPU', 'getPreferredCanvasFormat', 0, () => 'bgra8unorm');
    gpuGetters(gpuPrototype, 'GPU', ['wgslLanguageFeatures']);

    const gpuAdapterPrototype = gpuInterface('GPUAdapter');
    gpuGetters(gpuAdapterPrototype, 'GPUAdapter', ['features', 'limits', 'info']);
    const gpuQueueDescriptor = gpuDictionary('GPUQueueDescriptor', [], gpuLabelled);
    const gpuDeviceDescriptor = gpuDictionary('GPUDeviceDescriptor', [
        ['requiredFeatures', gpuSequence(gpuFeatureName), () => []],
        ['requiredLimits', gpuRecordOf(gpuString, (value, path) => value === undefined ? undefined : gpuU64(value, path)), () => []],
        ['defaultQueue', gpuQueueDescriptor, () => gpuQueueDescriptor()]], gpuLabelled);
    gpuAsyncMethod(gpuAdapterPrototype, 'GPUAdapter', 'requestDevice', 0, (adapter, descriptor) => {
        descriptor = gpuDeviceDescriptor(descriptor);
        for (let index = 0; index < descriptor.requiredFeatures.length; index++) {
            const feature = descriptor.requiredFeatures[index];
            if (!adapter.featureNames.includes(feature))
                gpuFail(`This adapter does not support the feature "${feature}"`);
        }
        if (adapter.consumed)
            throw new GpuDOMException('This adapter has already created a device', 'OperationError');
        const limits = gpuCreate(null);
        for (let index = 0; index < descriptor.requiredLimits.length; index++) {
            const [name, value] = descriptor.requiredLimits[index];
            if (value !== undefined) limits[name] = value;
        }
        const id = gpuId();
        return gpuRequest({op:'requestDevice', adapter:adapter.id, id, label:descriptor.label,
            features:descriptor.requiredFeatures, limits}, value => {
            adapter.consumed = true;
            return gpuCreateDevice(id, descriptor, adapter, value);
        });
    });
