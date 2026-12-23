    // Bind groups, layouts, shader modules and pipelines.
    // https://gpuweb.github.io/gpuweb/#bindings
    gpuLabel(gpuInterface('GPUBindGroupLayout'), 'GPUBindGroupLayout');
    gpuLabel(gpuInterface('GPUBindGroup'), 'GPUBindGroup');
    gpuLabel(gpuInterface('GPUPipelineLayout'), 'GPUPipelineLayout');
    const gpuLayoutEntry = gpuDictionary('GPUBindGroupLayoutEntry', [
        ['binding', gpuU32, gpuRequired], ['visibility', gpuU32, gpuRequired],
        ['buffer', gpuDictionary('GPUBufferBindingLayout', [
            ['type', gpuEnum('GPUBufferBindingType', ['uniform', 'storage', 'read-only-storage']), 'uniform'],
            ['hasDynamicOffset', gpuBoolean, false], ['minBindingSize', gpuU64, 0]])],
        ['sampler', gpuDictionary('GPUSamplerBindingLayout', [
            ['type', gpuEnum('GPUSamplerBindingType', ['filtering', 'non-filtering', 'comparison']), 'filtering']])],
        ['texture', gpuDictionary('GPUTextureBindingLayout', [
            ['sampleType', gpuEnum('GPUTextureSampleType', ['float', 'unfilterable-float', 'depth', 'sint', 'uint']), 'float'],
            ['viewDimension', gpuViewDimension, '2d'], ['multisampled', gpuBoolean, false]])],
        ['storageTexture', gpuDictionary('GPUStorageTextureBindingLayout', [
            ['access', gpuEnum('GPUStorageTextureAccess', ['write-only', 'read-only', 'read-write']), 'write-only'],
            ['format', gpuTextureFormat, gpuRequired], ['viewDimension', gpuViewDimension, '2d']])],
        ['externalTexture', gpuDictionary('GPUExternalTextureBindingLayout', [])]]);
    gpuFactory('createBindGroupLayout', 'GPUBindGroupLayout', gpuDictionary('GPUBindGroupLayoutDescriptor',
        [['entries', gpuSequence(gpuLayoutEntry), gpuRequired]], gpuLabelled), (device, descriptor) => {
        for (let index = 0; index < descriptor.entries.length; index++)
            gpuCheckFormat(device, descriptor.entries[index].storageTexture?.format);
        return {};
    });
    gpuFactory('createPipelineLayout', 'GPUPipelineLayout', gpuDictionary('GPUPipelineLayoutDescriptor', [
        ['bindGroupLayouts', gpuSequence(gpuNullable(gpuReference('GPUBindGroupLayout'))), gpuRequired],
        ['immediateSize', gpuU32, 0]], gpuLabelled), () => ({}));

    const gpuBufferBinding = gpuDictionary('GPUBufferBinding', [
        ['buffer', gpuReference('GPUBuffer'), gpuRequired], ['offset', gpuU64, 0], ['size', gpuU64]]);
    const gpuResource = value => {
        for (const type of ['GPUSampler', 'GPUTexture', 'GPUTextureView', 'GPUBuffer', 'GPUExternalTexture'])
            if (gpuIs(value, type)) return {buffer:gpuReference(type)(value)};
        return gpuBufferBinding(value);
    };
    gpuFactory('createBindGroup', 'GPUBindGroup', gpuDictionary('GPUBindGroupDescriptor', [
        ['layout', gpuReference('GPUBindGroupLayout'), gpuRequired],
        ['entries', gpuSequence(gpuDictionary('GPUBindGroupEntry',
            [['binding', gpuU32, gpuRequired], ['resource', gpuResource, gpuRequired]])), gpuRequired]], gpuLabelled),
        (device, descriptor) => {
            for (let index = 0; index < descriptor.entries.length; index++) {
                const entry = descriptor.entries[index], {buffer, offset, size} = entry.resource;
                entry.resource = buffer;
                entry.offset = offset;
                entry.size = size;
            }
            return {};
        });

    const gpuAutoLayout = value => {
        if (gpuIs(value, 'GPUPipelineLayout')) return gpuReference('GPUPipelineLayout')(value);
        if (`${value}` !== 'auto') gpuFail('A pipeline layout must be a GPUPipelineLayout or "auto"');
        return null;
    };
    const gpuModulePrototype = gpuInterface('GPUShaderModule');
    gpuLabel(gpuModulePrototype, 'GPUShaderModule');
    gpuFactory('createShaderModule', 'GPUShaderModule', gpuDictionary('GPUShaderModuleDescriptor', [
        ['code', gpuUsv, gpuRequired], ['compilationHints', gpuSequence(gpuDictionary('GPUShaderModuleCompilationHint',
            [['entryPoint', gpuUsv, gpuRequired], ['layout', gpuAutoLayout]])), () => []]], gpuLabelled),
        (device, descriptor) => {
            delete descriptor.compilationHints; // Hints may be ignored.
            return {};
        });
    const gpuMessagePrototype = gpuInterface('GPUCompilationMessage');
    gpuGetter(gpuMessagePrototype, 'GPUCompilationMessage', 'type', record => record.kind);
    gpuGetters(gpuMessagePrototype, 'GPUCompilationMessage', ['message', 'lineNum', 'linePos', 'offset', 'length']);
    gpuGetters(gpuInterface('GPUCompilationInfo'), 'GPUCompilationInfo', ['messages']);
    gpuAsyncMethod(gpuModulePrototype, 'GPUShaderModule', 'getCompilationInfo', 0, module =>
        gpuRequest({op:'compilationInfo', module:module.id}, value => {
            const messages = [];
            for (let index = 0; index < value.length; index++) {
                const message = value[index];
                message.kind = message.type;
                gpuPush(messages, gpuWrap('GPUCompilationMessage', message));
            }
            return gpuWrap('GPUCompilationInfo', {messages:Object.freeze(messages)});
        }));

    const gpuStage = (name, members) => gpuDictionary(name, [
        ['module', gpuReference('GPUShaderModule'), gpuRequired], ['entryPoint', gpuUsv],
        ['constants', gpuRecordOf(gpuUsv, gpuF64), () => []], ...members]);
    const gpuStageOf = state => ({module:state.module, entryPoint:state.entryPoint, constants:state.constants});
    const gpuPipelineBase = gpuDictionary('GPUPipelineDescriptorBase', [['layout', gpuAutoLayout, gpuRequired]], gpuLabelled);
    const gpuComputeDescriptor = gpuDictionary('GPUComputePipelineDescriptor',
        [['compute', gpuStage('GPUProgrammableStage', []), gpuRequired]], gpuPipelineBase);

    const gpuStencilFace = gpuDictionary('GPUStencilFaceState', [['compare', gpuCompare, 'always'],
        ['failOp', gpuStencilOperation, 'keep'], ['depthFailOp', gpuStencilOperation, 'keep'],
        ['passOp', gpuStencilOperation, 'keep']]);
    const gpuBlendComponent = gpuDictionary('GPUBlendComponent', [['operation', gpuBlendOperation, 'add'],
        ['srcFactor', gpuBlendFactor, 'one'], ['dstFactor', gpuBlendFactor, 'zero']]);
    const gpuPrimitive = gpuDictionary('GPUPrimitiveState', [
        ['topology', gpuEnum('GPUPrimitiveTopology',
            ['point-list', 'line-list', 'line-strip', 'triangle-list', 'triangle-strip']), 'triangle-list'],
        ['stripIndexFormat', gpuIndexFormat], ['frontFace', gpuEnum('GPUFrontFace', ['ccw', 'cw']), 'ccw'],
        ['cullMode', gpuEnum('GPUCullMode', ['none', 'front', 'back']), 'none'], ['unclippedDepth', gpuBoolean, false]]);
    const gpuMultisample = gpuDictionary('GPUMultisampleState', [['count', gpuU32, 1], ['mask', gpuU32, 0xffffffff],
        ['alphaToCoverageEnabled', gpuBoolean, false]]);
    const gpuVertexLayout = gpuDictionary('GPUVertexBufferLayout', [['arrayStride', gpuU64, gpuRequired],
        ['stepMode', gpuEnum('GPUVertexStepMode', ['vertex', 'instance']), 'vertex'],
        ['attributes', gpuSequence(gpuDictionary('GPUVertexAttribute', [['format', gpuVertexFormat, gpuRequired],
            ['offset', gpuU64, gpuRequired], ['shaderLocation', gpuU32, gpuRequired]])), gpuRequired]]);
    const gpuColorTarget = gpuDictionary('GPUColorTargetState', [['format', gpuTextureFormat, gpuRequired],
        ['blend', gpuDictionary('GPUBlendState', [['color', gpuBlendComponent, gpuRequired],
            ['alpha', gpuBlendComponent, gpuRequired]])], ['writeMask', gpuU32, 15]]);
    const gpuRenderDescriptor = gpuDictionary('GPURenderPipelineDescriptor', [
        ['vertex', gpuStage('GPUVertexState', [['buffers', gpuSequence(gpuNullable(gpuVertexLayout)), () => []]]), gpuRequired],
        ['primitive', gpuPrimitive, () => gpuPrimitive()],
        ['depthStencil', gpuDictionary('GPUDepthStencilState', [
            ['format', gpuTextureFormat, gpuRequired], ['depthWriteEnabled', gpuBoolean], ['depthCompare', gpuCompare],
            ['stencilFront', gpuStencilFace, () => gpuStencilFace()], ['stencilBack', gpuStencilFace, () => gpuStencilFace()],
            ['stencilReadMask', gpuU32, 0xffffffff], ['stencilWriteMask', gpuU32, 0xffffffff], ['depthBias', gpuI32, 0],
            ['depthBiasSlopeScale', gpuF32, 0], ['depthBiasClamp', gpuF32, 0]])],
        ['multisample', gpuMultisample, () => gpuMultisample()],
        ['fragment', gpuStage('GPUFragmentState', [['targets', gpuSequence(gpuNullable(gpuColorTarget)), gpuRequired]])]
    ], gpuPipelineBase);
    const gpuRenderMessage = (device, descriptor) => {
        descriptor = gpuRenderDescriptor(descriptor);
        const {vertex, fragment} = descriptor;
        gpuCheckFormat(device, descriptor.depthStencil?.format);
        descriptor.vertex = {stage:gpuStageOf(vertex), buffers:vertex.buffers};
        if (fragment) {
            for (let index = 0; index < fragment.targets.length; index++)
                gpuCheckFormat(device, fragment.targets[index]?.format);
            descriptor.fragment = {stage:gpuStageOf(fragment), targets:fragment.targets};
        }
        return descriptor;
    };

    const gpuPipeline = (type, operation, convert) => {
        const prototype = gpuInterface(type);
        gpuLabel(prototype, type);
        gpuMethod(prototype, type, 'getBindGroupLayout', 1, (pipeline, index) => {
            index = +index >>> 0;
            const {record, wrapper} = gpuNew('GPUBindGroupLayout', pipeline.device, '');
            gpuPost({op:'pipelineLayoutOf', pipeline:pipeline.id, id:record.id, index});
            return wrapper;
        });
        gpuMethod(gpuDevicePrototype, 'GPUDevice', operation, 1, (device, descriptor) => {
            const message = convert(device, descriptor);
            const {record, wrapper} = gpuNew(type, device, message.label);
            message.op = operation;
            message.device = device.id;
            message.id = record.id;
            gpuPost(message);
            return wrapper;
        });
        gpuAsyncMethod(gpuDevicePrototype, 'GPUDevice', `${operation}Async`, 1, (device, descriptor) => {
            const message = convert(device, descriptor), id = gpuId();
            message.op = operation;
            message.device = device.id;
            message.id = id;
            // The wrapper exists only after success, so nothing releases a failed one.
            return gpuRequest(message, () => gpuWrap(type, {id, device, label:message.label}));
        });
    };
    gpuPipeline('GPUComputePipeline', 'createComputePipeline', (device, descriptor) => gpuComputeDescriptor(descriptor));
    gpuPipeline('GPURenderPipeline', 'createRenderPipeline', gpuRenderMessage);
