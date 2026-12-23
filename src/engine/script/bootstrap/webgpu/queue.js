    // https://gpuweb.github.io/gpuweb/#gpuqueue
    const gpuQueuePrototype = gpuInterface('GPUQueue');
    gpuLabel(gpuQueuePrototype, 'GPUQueue');
    gpuMethod(gpuQueuePrototype, 'GPUQueue', 'submit', 1, (queue, buffers) => {
        const records = idlSequence(buffers, buffer => gpuRecord(buffer, 'GPUCommandBuffer'));
        const ids = [];
        let reused = false;
        for (let index = 0; index < records.length; index++) {
            reused ||= records[index].submitted === true;
            records[index].submitted = true;
            gpuPush(ids, records[index].id);
        }
        // Submission consumes every buffer, even when validation fails.
        if (reused) gpuReport(queue.device, 'A command buffer was submitted more than once');
        else gpuPost({op:'submit', device:queue.device.id, buffers:ids});
    });
    gpuAsyncMethod(gpuQueuePrototype, 'GPUQueue', 'onSubmittedWorkDone', 0, queue =>
        gpuRequest({op:'workDone', device:queue.device.id}, () => undefined));

    gpuMethod(gpuQueuePrototype, 'GPUQueue', 'writeBuffer', 3, (queue, buffer, bufferOffset, data, dataOffset = 0, size = undefined) => {
        const id = gpuRecord(buffer, 'GPUBuffer').id;
        bufferOffset = gpuU64(bufferOffset, 'bufferOffset');
        const source = gpuSourceRange(data, gpuU64(dataOffset, 'dataOffset'),
            size === undefined ? undefined : gpuU64(size, 'size'), 'data');
        if (canvasPrivateByteLength(source) % 4 !== 0)
            throw new GpuDOMException('writeBuffer needs a multiple of 4 bytes', 'OperationError');
        // Written out because a frame may make hundreds of these.
        gpuPostText(`{"op":"writeBuffer","device":${queue.device.id},"buffer":${id},"offset":${bufferOffset}}`, source);
    });
    const gpuDataLayout = gpuDictionary('GPUTexelCopyBufferLayout',
        [['offset', gpuU64, 0], ['bytesPerRow', gpuU32], ['rowsPerImage', gpuU32]]);
    gpuMethod(gpuQueuePrototype, 'GPUQueue', 'writeTexture', 4, (queue, destination, data, layout, size) => {
        destination = gpuCopyTexture(destination);
        let bytes = gpuSource(data, 'data').bytes;
        layout = gpuDataLayout(layout);
        size = gpuExtent(size, 'size');
        // Leave out bytes before the image. An offset past the data must still
        // reach validation unchanged.
        if (layout.offset !== 0 && layout.offset <= canvasPrivateByteLength(bytes)) {
            bytes = new GpuBytes(canvasPrivateBuffer(bytes), canvasPrivateOffset(bytes) + layout.offset,
                canvasPrivateByteLength(bytes) - layout.offset);
            layout.offset = 0;
        }
        gpuPost({op:'writeTexture', device:queue.device.id, destination, layout, size}, bytes);
    });

    // Images. Only origin-clean pixels may enter a texture, because a shader
    // can always copy them into a readable buffer.
    // https://gpuweb.github.io/gpuweb/#dom-gpuqueue-copyexternalimagetotexture
    const gpuImageSource = value => gpuObject(value) && webGl2IsImage(value) ? value : gpuFail('Unsupported image source');
    const gpuIsCanvas = value => canvasSourceSetHas(offscreenCanvasBrands, value) || canvasSourceElement(value, 'canvas');
    const gpuImageInfo = gpuDictionary('GPUCopyExternalImageSourceInfo', [
        ['source', gpuImageSource, gpuRequired], ['origin', gpuOrigin2, () => [0, 0]], ['flipY', gpuBoolean, false]]);
    const gpuImageTarget = gpuDictionary('GPUCopyExternalImageDestInfo', [
        ['colorSpace', gpuColorSpace, 'srgb'], ['premultipliedAlpha', gpuBoolean, false]], gpuCopyTexture);
    const gpuImagePixels = source => {
        // A canvas that never had a context has no image to copy.
        const canvas = canvasPrivateWeakHas(canvasStates, source) ? canvasPrivateWeakGet(canvasStates, source) : null;
        if (canvas ? canvas.mode === 'none' && !canvas.placeholder : gpuIsCanvas(source))
            throw new GpuDOMException('The source canvas has no rendering context', 'OperationError');
        const snapshot = webGlIsVideoSource(source) ? webGlVideoSnapshot(source) : imageSourceSnapshot(source, true);
        const pixels = snapshot.pixels;
        return {width:snapshot.width, height:snapshot.height,
            bytes:new GpuBytes(canvasPrivateBuffer(pixels), canvasPrivateOffset(pixels), canvasPrivateByteLength(pixels))};
    };
    gpuMethod(gpuQueuePrototype, 'GPUQueue', 'copyExternalImageToTexture', 3, (queue, source, destination, size) => {
        source = gpuImageInfo(source);
        const target = gpuImageTarget(destination);
        size = gpuExtent(size, 'copySize');
        const {width, height, bytes} = gpuImagePixels(source.source);
        if (source.origin[0] + size[0] > width || source.origin[1] + size[1] > height || size[2] > 1)
            throw new GpuDOMException('The copy is larger than its source image', 'OperationError');
        const {texture, mipLevel, origin, aspect} = target;
        gpuPost({op:'copyExternalImage', device:queue.device.id, sourceWidth:width, sourceHeight:height,
            sourceOrigin:source.origin, flipY:source.flipY, destination:{texture, mipLevel, origin, aspect},
            premultipliedAlpha:target.premultipliedAlpha, displayP3:target.colorSpace === 'display-p3', size}, bytes);
    });

    // An import is a copy of the current frame. It expires with the task that
    // made it for a video element, so a page importing every frame does not
    // keep each one until garbage collection.
    // https://gpuweb.github.io/gpuweb/#external-texture-creation
    const gpuExternalDescriptor = gpuDictionary('GPUExternalTextureDescriptor', [
        ['source', value => webGlIsVideoSource(value) || gpuObject(value) && canvasPrivateWeakHas(videoFrameStates, value)
            ? value : gpuFail('An external texture needs a video element or a VideoFrame'), gpuRequired],
        ['colorSpace', gpuColorSpace, 'srgb']], gpuLabelled);
    gpuMethod(gpuDevicePrototype, 'GPUDevice', 'importExternalTexture', 1, (device, descriptor) => {
        descriptor = gpuExternalDescriptor(descriptor);
        const {width, height, bytes} = gpuImagePixels(descriptor.source);
        const {record, wrapper} = gpuNew('GPUExternalTexture', device, descriptor.label);
        gpuPost({op:'importExternalTexture', device:device.id, id:record.id, label:descriptor.label, width, height}, bytes);
        // The task names the wrapper, so collection cannot release it first.
        if (webGlIsVideoSource(descriptor.source))
            queueWebGpuTask(() => gpuPost({op:'destroy', id:gpuRecord(wrapper, 'GPUExternalTexture').id}), 0);
        return wrapper;
    });
