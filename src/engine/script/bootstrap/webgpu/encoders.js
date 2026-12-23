    // Command recording.
    // https://gpuweb.github.io/gpuweb/#command-encoding
    //
    // Calls append doubles to one packet per encoder, in call order and without
    // validation; the owner replays them and reports WebGPU's encoder errors.
    // Hot methods avoid rest parameters: pages record thousands per frame.
    const gpuOps = gpuCreate(null);
    for (const name of Object.keys(webGpuOperations)) gpuOps[name] = webGpuOperations[name];
    const GpuDoubles = Float64Array;
    const gpuPacket = () => ({words:new GpuDoubles(64), length:0, strings:[], retained:null, current:0, passes:0,
        finished:false});
    const gpuReserve = (packet, count) => {
        const needed = packet.length + count;
        if (needed <= canvasPrivateCount(packet.words)) return;
        const words = new GpuDoubles(canvasPrivateMath.max(needed, canvasPrivateCount(packet.words) * 2));
        gpuBytesSet(words, packet.words);
        packet.words = words;
    };
    /// Begin one operation of `encoder`, or return null when recording is over.
    const gpuBegin = (encoder, operation, count) => {
        const packet = encoder.packet;
        if (packet.finished || encoder.ended) {
            gpuReport(encoder.device, `${encoder.type} is already finished`);
            return null;
        }
        gpuReserve(packet, count + 3);
        const words = packet.words;
        if (packet.current !== encoder.pass) {
            words[packet.length++] = gpuOps.usePass;
            words[packet.length++] = packet.current = encoder.pass;
        }
        words[packet.length++] = operation;
        return packet;
    };
    const gpuText = (encoder, operation, text) => {
        const packet = gpuBegin(encoder, operation, 1);
        if (!packet) return;
        packet.words[packet.length++] = packet.strings.length;
        gpuPush(packet.strings, text);
    };
    /// Record operands already converted to numbers.
    const gpuRecordCommand = (encoder, operation, values) => {
        const packet = gpuBegin(encoder, operation, values.length);
        if (packet) for (let index = 0; index < values.length; index++) packet.words[packet.length++] = values[index];
    };
    /// Keep an object alive with its packet. Frames name thousands, and a linked list needs neither
    /// an author's `Array.prototype` nor a property definition for each.
    const gpuRetain = (packet, value) => {
        // Consecutive calls usually repeat the same few objects.
        const last = packet.retained;
        if (last === null || last.value !== value) packet.retained = {value, before:last};
    };
    const gpuUse = (encoder, value, type) => {
        const record = gpuRecord(value, type);
        if (!encoder.packet.finished) gpuRetain(encoder.packet, value);
        return record.id;
    };
    /// Convert a descriptor while keeping every object it names alive.
    const gpuConvertRetained = (encoder, convert, value) => {
        const outer = gpuRetained;
        gpuRetained = encoder.packet;
        try { return convert(value); } finally { gpuRetained = outer; }
    };
    const gpuOptional = (value, path) => value === undefined ? NaN : gpuU64(value, path);

    const gpuDebugCommands = (prototype, type) => {
        gpuMethod(prototype, type, 'pushDebugGroup', 1, (encoder, label) => gpuText(encoder, gpuOps.pushDebugGroup, gpuUsv(label)));
        gpuMethod(prototype, type, 'popDebugGroup', 0, encoder => { gpuBegin(encoder, gpuOps.popDebugGroup, 0); });
        gpuMethod(prototype, type, 'insertDebugMarker', 1, (encoder, label) => gpuText(encoder, gpuOps.insertDebugMarker, gpuUsv(label)));
    };
    const gpuFinish = (encoder, type, message) => {
        const packet = encoder.packet;
        const {record, wrapper} = gpuNew(type, encoder.device, message.finishLabel);
        if (packet.finished) {
            gpuReport(encoder.device, `${encoder.type} is already finished`);
            record.submitted = true;
            return wrapper;
        }
        packet.finished = true;
        message.device = encoder.device.id;
        message.id = record.id;
        message.strings = packet.strings;
        gpuPost(message, new GpuBytes(canvasPrivateBuffer(packet.words), 0, packet.length * 8));
        packet.words = packet.strings = packet.retained = null;
        return wrapper;
    };

    gpuLabel(gpuInterface('GPUCommandBuffer'), 'GPUCommandBuffer');
    const gpuEncoderPrototype = gpuInterface('GPUCommandEncoder');
    gpuLabel(gpuEncoderPrototype, 'GPUCommandEncoder');
    gpuMethod(gpuDevicePrototype, 'GPUDevice', 'createCommandEncoder', 0, (device, descriptor) =>
        gpuWrap('GPUCommandEncoder', {device, label:gpuLabelled(descriptor).label, packet:gpuPacket(), pass:0, ended:false}));
    gpuMethod(gpuEncoderPrototype, 'GPUCommandEncoder', 'finish', 0, (encoder, descriptor) =>
        gpuFinish(encoder, 'GPUCommandBuffer', {op:'encodeCommands', label:encoder.label,
            finishLabel:gpuLabelled(descriptor).label}));

    const gpuTimestampWrites = gpuDictionary('GPURenderPassTimestampWrites', [
        ['querySet', gpuReference('GPUQuerySet'), gpuRequired], ['beginningOfPassWriteIndex', gpuU32],
        ['endOfPassWriteIndex', gpuU32]]);
    const gpuLoad = gpuEnum('GPULoadOp', ['load', 'clear']), gpuStore = gpuEnum('GPUStoreOp', ['store', 'discard']);
    const gpuRenderPass = gpuDictionary('GPURenderPassDescriptor', [
        ['colorAttachments', gpuSequence(gpuNullable(gpuDictionary('GPURenderPassColorAttachment', [
            ['view', gpuTextureOrView, gpuRequired], ['depthSlice', gpuU32], ['resolveTarget', gpuTextureOrView],
            ['clearValue', gpuColor, () => [0, 0, 0, 0]], ['loadOp', gpuLoad, gpuRequired], ['storeOp', gpuStore, gpuRequired]]))), gpuRequired],
        ['depthStencilAttachment', gpuDictionary('GPURenderPassDepthStencilAttachment', [
            ['view', gpuTextureOrView, gpuRequired], ['depthClearValue', gpuF32], ['depthLoadOp', gpuLoad],
            ['depthStoreOp', gpuStore], ['depthReadOnly', gpuBoolean, false], ['stencilClearValue', gpuU32, 0],
            ['stencilLoadOp', gpuLoad], ['stencilStoreOp', gpuStore], ['stencilReadOnly', gpuBoolean, false]])],
        ['occlusionQuerySet', gpuReference('GPUQuerySet')], ['timestampWrites', gpuTimestampWrites],
        ['maxDrawCount', gpuU64, 50000000]], gpuLabelled);
    const gpuComputePass = gpuDictionary('GPUComputePassDescriptor', [['timestampWrites', gpuTimestampWrites]], gpuLabelled);
    const gpuPass = (method, type, operation, convert, required) =>
        gpuMethod(gpuEncoderPrototype, 'GPUCommandEncoder', method, required, (encoder, descriptor) => {
            const packet = encoder.packet;
            descriptor = packet.finished ? convert(descriptor) : gpuConvertRetained(encoder, convert, descriptor);
            const pass = {device:encoder.device, label:descriptor.label, packet, pass:0, ended:packet.finished};
            if (packet.finished) gpuReport(encoder.device, 'The command encoder is already finished');
            else {
                gpuText(encoder, operation, gpuStringify(descriptor));
                pass.pass = ++packet.passes;
            }
            return gpuWrap(type, pass);
        });
    gpuPass('beginRenderPass', 'GPURenderPassEncoder', gpuOps.beginRenderPass, gpuRenderPass, 1);
    gpuPass('beginComputePass', 'GPUComputePassEncoder', gpuOps.beginComputePass, gpuComputePass, 0);

    // Copies.
    const gpuCopyBuffer = gpuDictionary('GPUTexelCopyBufferInfo', [['buffer', gpuReference('GPUBuffer'), gpuRequired]],
        gpuDictionary('GPUTexelCopyBufferLayout', [['offset', gpuU64, 0], ['bytesPerRow', gpuU32], ['rowsPerImage', gpuU32]]));
    const gpuCopyTexture = gpuDictionary('GPUTexelCopyTextureInfo', [
        ['texture', gpuReference('GPUTexture'), gpuRequired], ['mipLevel', gpuU32, 0],
        ['origin', gpuOrigin3, () => [0, 0, 0]], ['aspect', gpuTextureAspect, 'all']]);
    const gpuAspects = {__proto__:null, all:0, 'stencil-only':1, 'depth-only':2};
    const gpuBufferSide = side => [side.buffer, side.offset, side.bytesPerRow ?? NaN, side.rowsPerImage ?? NaN];
    const gpuTextureSide = side => [side.texture, side.mipLevel, side.origin[0], side.origin[1], side.origin[2], gpuAspects[side.aspect]];
    const gpuCopy = (name, source, destination, reversed) =>
        gpuMethod(gpuEncoderPrototype, 'GPUCommandEncoder', name, 3, (encoder, from, to, size) => {
            const sides = gpuConvertRetained(encoder, () => [source(from), destination(to)]);
            const flat = side => side.texture === undefined ? gpuBufferSide(side) : gpuTextureSide(side);
            const [first, second] = reversed ? [sides[1], sides[0]] : sides;
            gpuRecordCommand(encoder, gpuOps[name], [...flat(first), ...flat(second), ...gpuExtent(size)]);
        });
    gpuCopy('copyBufferToTexture', gpuCopyBuffer, gpuCopyTexture, false);
    // The packet always names the buffer side first.
    gpuCopy('copyTextureToBuffer', gpuCopyTexture, gpuCopyBuffer, true);
    gpuCopy('copyTextureToTexture', gpuCopyTexture, gpuCopyTexture, false);
    gpuMethod(gpuEncoderPrototype, 'GPUCommandEncoder', 'copyBufferToBuffer', 2, (encoder, source, ...rest) => {
        // Overload resolution: the second argument is a buffer or an offset.
        let sourceOffset = 0, destination, destinationOffset = 0, size;
        if (rest.length < 3 || gpuIs(rest[0], 'GPUBuffer')) [destination, size] = rest;
        else [sourceOffset, destination, destinationOffset, size] = rest;
        gpuRecordCommand(encoder, gpuOps.copyBufferToBuffer, [gpuUse(encoder, source, 'GPUBuffer'), gpuU64(sourceOffset, 'sourceOffset'),
            gpuUse(encoder, destination, 'GPUBuffer'), gpuU64(destinationOffset, 'destinationOffset'), gpuOptional(size, 'size')]);
    });
    gpuMethod(gpuEncoderPrototype, 'GPUCommandEncoder', 'clearBuffer', 1, (encoder, buffer, offset = 0, size = undefined) =>
        gpuRecordCommand(encoder, gpuOps.clearBuffer, [gpuUse(encoder, buffer, 'GPUBuffer'), gpuU64(offset, 'offset'), gpuOptional(size, 'size')]));
    gpuMethod(gpuEncoderPrototype, 'GPUCommandEncoder', 'resolveQuerySet', 5, (encoder, querySet, first, count, buffer, offset) =>
        gpuRecordCommand(encoder, gpuOps.resolveQuerySet, [gpuUse(encoder, querySet, 'GPUQuerySet'), gpuU32(first, 'firstQuery'),
            gpuU32(count, 'queryCount'), gpuUse(encoder, buffer, 'GPUBuffer'), gpuU64(offset, 'destinationOffset')]));
    gpuDebugCommands(gpuEncoderPrototype, 'GPUCommandEncoder');
