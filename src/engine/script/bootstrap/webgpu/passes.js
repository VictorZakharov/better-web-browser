    // Commands inside passes and render bundles.
    /// Define a method whose fixed arguments are read directly, not as a list.
    const gpuHot = (prototype, name, required, method) => {
        gpuDefine(method, 'name', {value:name, configurable:true});
        gpuDefineMethod(prototype, name, required, method);
    };
    const gpuNeed = (count, required, name) => { if (count < required) gpuFail(`${name} requires ${required} arguments`); };
    const GpuWords32 = Uint32Array;
    const gpuTypedTag = Function.prototype.call.bind(
        Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), Symbol.toStringTag).get);
    const gpuIsView = ArrayBuffer.isView;
    const gpuViewBuffer = value => gpuTypedTag(value) === undefined ? gpuDataViewBuffer(value) : canvasPrivateBuffer(value);
    const gpuDataViewBuffer = Function.prototype.call.bind(Object.getOwnPropertyDescriptor(DataView.prototype, 'buffer').get);
    const gpuDataViewOffset = Function.prototype.call.bind(Object.getOwnPropertyDescriptor(DataView.prototype, 'byteOffset').get);
    const gpuDataViewLength = Function.prototype.call.bind(Object.getOwnPropertyDescriptor(DataView.prototype, 'byteLength').get);
    const gpuBufferLength = Function.prototype.call.bind(Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength').get);
    const gpuSharedLength = typeof SharedArrayBuffer === 'undefined' ? null :
        Function.prototype.call.bind(Object.getOwnPropertyDescriptor(SharedArrayBuffer.prototype, 'byteLength').get);
    /// AllowSharedBufferSource as bytes plus the unit its offsets count in.
    const gpuSource = (value, path) => {
        if (gpuIsView(value)) {
            if (gpuTypedTag(value) === undefined)
                return {bytes:new GpuBytes(gpuDataViewBuffer(value), gpuDataViewOffset(value), gpuDataViewLength(value)), unit:1};
            const length = canvasPrivateByteLength(value), count = canvasPrivateCount(value);
            return {bytes:new GpuBytes(canvasPrivateBuffer(value), canvasPrivateOffset(value), length), unit:count ? length / count : 1};
        }
        try { gpuBufferLength(value); return {bytes:new GpuBytes(value), unit:1}; } catch (_) { /* Not an ArrayBuffer. */ }
        try { if (gpuSharedLength) { gpuSharedLength(value); return {bytes:new GpuBytes(value), unit:1}; } } catch (_) { /* Nor shared. */ }
        return gpuFail(`${path} is not a buffer source`);
    };
    /// The `[offset, offset + size)` elements of a source, or an OperationError.
    const gpuSourceRange = (value, offset, size, path) => {
        const {bytes, unit} = gpuSource(value, path), length = canvasPrivateByteLength(bytes);
        const start = offset * unit, count = size === undefined ? length - start : size * unit;
        if (start > length || count < 0 || start + count > length)
            throw new GpuDOMException(`${path} range exceeds its data`, 'OperationError');
        return new GpuBytes(canvasPrivateBuffer(bytes), canvasPrivateOffset(bytes) + start, count);
    };

    const gpuBindingCommands = (prototype, type) => {
        gpuHot(prototype, 'setBindGroup', 2, function(index, group, offsets, start, count) {
            const encoder = gpuRecord(this, type);
            gpuNeed(arguments.length, 2, 'setBindGroup');
            index = gpuU32(index, 'index');
            const id = group === null || group === undefined ? 0 : gpuUse(encoder, group, 'GPUBindGroup');
            let source = offsets, first = 0, total = 0;
            if (arguments.length > 3) {
                gpuNeed(arguments.length, 5, 'setBindGroup');
                if (!gpuIsView(offsets) || gpuTypedTag(offsets) !== 'Uint32Array') gpuFail('Dynamic offsets are not a Uint32Array');
                first = gpuU64(start, 'dynamicOffsetsDataStart');
                total = gpuU32(count, 'dynamicOffsetsDataLength');
                if (first + total > canvasPrivateCount(offsets)) throw new RangeError('Dynamic offsets exceed their data');
            } else if (offsets !== undefined) {
                source = idlSequence(offsets, value => gpuU32(value, 'dynamicOffsets'));
                total = source.length;
            }
            const packet = gpuBegin(encoder, gpuOps.setBindGroup, 3 + total);
            if (!packet) return;
            const words = packet.words;
            words[packet.length++] = index;
            words[packet.length++] = id;
            words[packet.length++] = total;
            for (let offset = 0; offset < total; offset++) words[packet.length++] = source[first + offset];
        });
        gpuMethod(prototype, type, 'setImmediates', 2, (encoder, offset, data, dataOffset = 0, size = undefined) => {
            offset = gpuU32(offset, 'rangeOffset');
            const source = gpuSourceRange(data, gpuU64(dataOffset, 'dataOffset'),
                size === undefined ? undefined : gpuU64(size, 'dataSize'), 'data');
            const length = canvasPrivateByteLength(source);
            // Packets carry whole words. A partial word is an encoder error, as
            // is a misaligned offset, so report it through the latter.
            if (length % 4 !== 0) offset = offset - offset % 4 + 1;
            const count = gpuTrunc(length / 4), copy = new GpuBytes(count * 4);
            gpuBytesSet(copy, new GpuBytes(canvasPrivateBuffer(source), canvasPrivateOffset(source), count * 4));
            gpuRecordCommand(encoder, gpuOps.setImmediates, [offset, count, ...new GpuWords32(canvasPrivateBuffer(copy))]);
        });
        gpuDebugCommands(prototype, type);
    };
    const gpuEnd = (prototype, type) => gpuMethod(prototype, type, 'end', 0, pass => {
        if (gpuBegin(pass, gpuOps.end, 0)) pass.ended = true;
    });
    const gpuSetPipeline = (prototype, type, pipeline) => gpuHot(prototype, 'setPipeline', 1, function(value) {
        const encoder = gpuRecord(this, type), id = gpuUse(encoder, value, pipeline);
        const packet = gpuBegin(encoder, gpuOps.setPipeline, 1);
        if (packet) packet.words[packet.length++] = id;
    });
    const gpuIndirect = (prototype, type, name) => gpuMethod(prototype, type, name, 2, (encoder, buffer, offset) =>
        gpuRecordCommand(encoder, gpuOps[name], [gpuUse(encoder, buffer, 'GPUBuffer'), gpuU64(offset, 'indirectOffset')]));

    const gpuComputePrototype = gpuInterface('GPUComputePassEncoder');
    gpuLabel(gpuComputePrototype, 'GPUComputePassEncoder');
    gpuSetPipeline(gpuComputePrototype, 'GPUComputePassEncoder', 'GPUComputePipeline');
    gpuMethod(gpuComputePrototype, 'GPUComputePassEncoder', 'dispatchWorkgroups', 1, (pass, x, y = 1, z = 1) =>
        gpuRecordCommand(pass, gpuOps.dispatchWorkgroups, [gpuU32(x, 'workgroupCountX'), gpuU32(y, 'workgroupCountY'), gpuU32(z, 'workgroupCountZ')]));
    gpuIndirect(gpuComputePrototype, 'GPUComputePassEncoder', 'dispatchWorkgroupsIndirect');
    gpuEnd(gpuComputePrototype, 'GPUComputePassEncoder');
    gpuBindingCommands(gpuComputePrototype, 'GPUComputePassEncoder');

    const gpuRenderCommands = (prototype, type) => {
        gpuSetPipeline(prototype, type, 'GPURenderPipeline');
        gpuHot(prototype, 'setIndexBuffer', 2, function(buffer, format, offset = 0, size = undefined) {
            const encoder = gpuRecord(this, type);
            gpuNeed(arguments.length, 2, 'setIndexBuffer');
            const id = gpuUse(encoder, buffer, 'GPUBuffer');
            format = gpuIndexFormat(format, 'indexFormat') === 'uint16' ? 16 : 32;
            offset = gpuU64(offset, 'offset');
            size = gpuOptional(size, 'size');
            const packet = gpuBegin(encoder, gpuOps.setIndexBuffer, 4);
            if (!packet) return;
            const words = packet.words;
            words[packet.length++] = id;
            words[packet.length++] = format;
            words[packet.length++] = offset;
            words[packet.length++] = size;
        });
        gpuHot(prototype, 'setVertexBuffer', 2, function(slot, buffer, offset = 0, size = undefined) {
            const encoder = gpuRecord(this, type);
            gpuNeed(arguments.length, 2, 'setVertexBuffer');
            slot = gpuU32(slot, 'slot');
            const id = buffer === null || buffer === undefined ? 0 : gpuUse(encoder, buffer, 'GPUBuffer');
            offset = gpuU64(offset, 'offset');
            size = gpuOptional(size, 'size');
            const packet = gpuBegin(encoder, gpuOps.setVertexBuffer, 4);
            if (!packet) return;
            const words = packet.words;
            words[packet.length++] = slot;
            words[packet.length++] = id;
            words[packet.length++] = offset;
            words[packet.length++] = size;
        });
        gpuHot(prototype, 'draw', 1, function(vertexCount, instanceCount = 1, firstVertex = 0, firstInstance = 0) {
            const encoder = gpuRecord(this, type);
            gpuNeed(arguments.length, 1, 'draw');
            vertexCount = gpuU32(vertexCount, 'vertexCount');
            instanceCount = gpuU32(instanceCount, 'instanceCount');
            firstVertex = gpuU32(firstVertex, 'firstVertex');
            firstInstance = gpuU32(firstInstance, 'firstInstance');
            const packet = gpuBegin(encoder, gpuOps.draw, 4);
            if (!packet) return;
            const words = packet.words;
            words[packet.length++] = vertexCount;
            words[packet.length++] = instanceCount;
            words[packet.length++] = firstVertex;
            words[packet.length++] = firstInstance;
        });
        gpuHot(prototype, 'drawIndexed', 1, function(indexCount, instanceCount = 1, firstIndex = 0, baseVertex = 0, firstInstance = 0) {
            const encoder = gpuRecord(this, type);
            gpuNeed(arguments.length, 1, 'drawIndexed');
            indexCount = gpuU32(indexCount, 'indexCount');
            instanceCount = gpuU32(instanceCount, 'instanceCount');
            firstIndex = gpuU32(firstIndex, 'firstIndex');
            baseVertex = gpuI32(baseVertex, 'baseVertex');
            firstInstance = gpuU32(firstInstance, 'firstInstance');
            const packet = gpuBegin(encoder, gpuOps.drawIndexed, 5);
            if (!packet) return;
            const words = packet.words;
            words[packet.length++] = indexCount;
            words[packet.length++] = instanceCount;
            words[packet.length++] = firstIndex;
            words[packet.length++] = baseVertex;
            words[packet.length++] = firstInstance;
        });
        gpuIndirect(prototype, type, 'drawIndirect');
        gpuIndirect(prototype, type, 'drawIndexedIndirect');
        gpuBindingCommands(prototype, type);
    };

    const gpuPassPrototype = gpuInterface('GPURenderPassEncoder'), gpuPassType = 'GPURenderPassEncoder';
    gpuLabel(gpuPassPrototype, gpuPassType);
    gpuMethod(gpuPassPrototype, gpuPassType, 'setViewport', 6, (pass, ...values) => {
        const list = [];
        for (let index = 0; index < 6; index++) gpuPush(list, gpuF32(values[index], 'viewport'));
        gpuRecordCommand(pass, gpuOps.setViewport, list);
    });
    gpuMethod(gpuPassPrototype, gpuPassType, 'setScissorRect', 4, (pass, x, y, width, height) =>
        gpuRecordCommand(pass, gpuOps.setScissorRect, [gpuU32(x, 'x'), gpuU32(y, 'y'), gpuU32(width, 'width'), gpuU32(height, 'height')]));
    gpuMethod(gpuPassPrototype, gpuPassType, 'setBlendConstant', 1, (pass, color) =>
        gpuRecordCommand(pass, gpuOps.setBlendConstant, gpuColor(color, 'color')));
    gpuMethod(gpuPassPrototype, gpuPassType, 'setStencilReference', 1, (pass, reference) =>
        gpuRecordCommand(pass, gpuOps.setStencilReference, [gpuU32(reference, 'reference')]));
    gpuMethod(gpuPassPrototype, gpuPassType, 'beginOcclusionQuery', 1, (pass, index) =>
        gpuRecordCommand(pass, gpuOps.beginOcclusionQuery, [gpuU32(index, 'queryIndex')]));
    gpuMethod(gpuPassPrototype, gpuPassType, 'endOcclusionQuery', 0, pass => { gpuBegin(pass, gpuOps.endOcclusionQuery, 0); });
    gpuMethod(gpuPassPrototype, gpuPassType, 'executeBundles', 1, (pass, bundles) => {
        const ids = idlSequence(bundles, bundle => gpuUse(pass, bundle, 'GPURenderBundle'));
        gpuRecordCommand(pass, gpuOps.executeBundles, [ids.length, ...ids]);
    });
    gpuEnd(gpuPassPrototype, gpuPassType);
    gpuRenderCommands(gpuPassPrototype, gpuPassType);

    // https://gpuweb.github.io/gpuweb/#render-bundles
    gpuLabel(gpuInterface('GPURenderBundle'), 'GPURenderBundle');
    const gpuBundlePrototype = gpuInterface('GPURenderBundleEncoder');
    gpuLabel(gpuBundlePrototype, 'GPURenderBundleEncoder');
    const gpuDepthFormats = {__proto__:null, stencil8:true, depth16unorm:true, depth24plus:true,
        'depth24plus-stencil8':true, depth32float:true, 'depth32float-stencil8':true};
    const gpuBundleDescriptor = gpuDictionary('GPURenderBundleEncoderDescriptor', [
        ['depthReadOnly', gpuBoolean, false], ['stencilReadOnly', gpuBoolean, false]],
        gpuDictionary('GPURenderPassLayout', [['colorFormats', gpuSequence(gpuNullable(gpuTextureFormat)), gpuRequired],
            ['depthStencilFormat', gpuTextureFormat], ['sampleCount', gpuU32, 1]], gpuLabelled));
    gpuMethod(gpuDevicePrototype, 'GPUDevice', 'createRenderBundleEncoder', 1, (device, descriptor) => {
        const layout = gpuBundleDescriptor(descriptor);
        gpuCheckFormats(device, layout.colorFormats);
        gpuCheckFormat(device, layout.depthStencilFormat);
        const depth = layout.depthStencilFormat;
        let targets = depth === undefined ? 0 : 1;
        for (let index = 0; index < layout.colorFormats.length; index++) if (layout.colorFormats[index] !== null) targets++;
        if (targets === 0) gpuReport(device, 'A render bundle needs at least one attachment');
        else if (depth !== undefined && !gpuDepthFormats[depth]) gpuReport(device, `"${depth}" is not a depth or stencil format`);
        return gpuWrap('GPURenderBundleEncoder', {device, label:layout.label, layout, packet:gpuPacket(), pass:0, ended:false});
    });
    gpuMethod(gpuBundlePrototype, 'GPURenderBundleEncoder', 'finish', 0, (encoder, descriptor) =>
        gpuFinish(encoder, 'GPURenderBundle', {op:'encodeBundle', layout:encoder.layout, finishLabel:gpuLabelled(descriptor).label}));
    gpuRenderCommands(gpuBundlePrototype, 'GPURenderBundleEncoder');
