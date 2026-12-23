    // https://gpuweb.github.io/gpuweb/#gpubuffer
    //
    // Mapped memory is ordinary JavaScript memory. Read mappings arrive with the
    // owner's reply; written ranges travel back at unmap(). A MAP_WRITE buffer
    // changes only through mappings, so its contents are remembered here instead
    // of being read back from slow write-combined memory.
    const GpuArrayBuffer = ArrayBuffer, GpuSet = Set, GpuBytes = Uint8Array;
    const gpuTransfer = Function.prototype.call.bind(ArrayBuffer.prototype.transfer);
    const gpuBytesSet = Function.prototype.call.bind(Object.getPrototypeOf(Uint8Array.prototype).set);
    const gpuBytesFill = Function.prototype.call.bind(Object.getPrototypeOf(Uint8Array.prototype).fill);
    const GPU_MAP_READ = 1, GPU_MAP_WRITE = 2;
    const gpuMapped = webGlPrivateBrands();

    const gpuBufferPrototype = gpuInterface('GPUBuffer');
    gpuLabel(gpuBufferPrototype, 'GPUBuffer');
    gpuGetters(gpuBufferPrototype, 'GPUBuffer', ['size', 'usage', 'mapState']);
    const gpuBufferDescriptor = gpuDictionary('GPUBufferDescriptor', [
        ['size', gpuU64, gpuRequired], ['usage', gpuU32, gpuRequired], ['mappedAtCreation', gpuBoolean, false]], gpuLabelled);
    gpuFactory('createBuffer', 'GPUBuffer', gpuBufferDescriptor, (device, descriptor) => {
        const {size, usage, mappedAtCreation} = descriptor;
        if (mappedAtCreation && size % 4 !== 0)
            throw new RangeError('A buffer mapped at creation needs a size that is a multiple of 4');
        // Memory the owner would refuse must fail here, where only a RangeError
        // can report it, instead of exhausting the JavaScript heap later.
        if (mappedAtCreation && size > device.limitValues.maxBufferSize)
            throw new RangeError('The mapped buffer is larger than this device supports');
        descriptor.mapped = mappedAtCreation;
        const mapping = mappedAtCreation ? {mode:GPU_MAP_WRITE, offset:0, size, bytes:null, ranges:[]} : null;
        return {size, usage, mapState:'unmapped', mapping, pending:0, contents:null};
    }, 1, buffer => { if (buffer.mapping) gpuMapping(buffer, buffer.mapping); });
    const gpuMapping = (buffer, mapping) => {
        buffer.mapState = mapping ? 'mapped' : 'unmapped';
        buffer.mapping = mapping;
        // `device.destroy()` detaches every mapping; hold only mapped buffers.
        let buffers = gpuMapped.get(buffer.device);
        if (!buffers) gpuMapped.set(buffer.device, buffers = new GpuSet());
        if (mapping) canvasPrivateSetAdd(buffers, buffer);
        else canvasPrivateSetDelete(buffers, buffer);
    };

    gpuAsyncMethod(gpuBufferPrototype, 'GPUBuffer', 'mapAsync', 1, (buffer, mode, offset = 0, size = undefined) => {
        mode = gpuU32(mode, 'mode');
        offset = gpuU64(offset, 'offset');
        size = size === undefined ? Math.max(0, buffer.size - offset) : gpuU64(size, 'size');
        if (buffer.mapState !== 'unmapped') {
            gpuReport(buffer.device, 'mapAsync called on a buffer that is already mapped or pending');
            return gpuReject(new GpuDOMException('The buffer is already mapped or pending', 'OperationError'));
        }
        buffer.mapState = 'pending';
        const message = {op:'mapBuffer', device:buffer.device.id, buffer:buffer.id, mode, offset, size};
        const promise = gpuRequest(message, (value, bytes) => {
            buffer.pending = 0;
            let contents = mode === GPU_MAP_READ ? bytes || new GpuBytes(0) : null;
            if (mode === GPU_MAP_WRITE) contents = buffer.contents ??= new GpuBytes(buffer.size);
            gpuMapping(buffer, {mode, offset, size, bytes:contents, ranges:[]});
        });
        const request = buffer.pending = message.request;
        // Failure leaves the buffer unmapped unless a newer request replaced it.
        gpuThen(promise, undefined, () => {
            if (buffer.pending !== request) return;
            buffer.pending = 0;
            buffer.mapState = 'unmapped';
        });
        return promise;
    });
    const gpuThen = Function.prototype.call.bind(Promise.prototype.then);

    gpuMethod(gpuBufferPrototype, 'GPUBuffer', 'getMappedRange', 0, (buffer, offset = 0, size = undefined) => {
        offset = gpuU64(offset, 'offset');
        size = size === undefined ? Math.max(0, buffer.size - offset) : gpuU64(size, 'size');
        const mapping = buffer.mapping, fail = message => { throw new GpuDOMException(message, 'OperationError'); };
        if (!mapping) fail('The buffer is not mapped');
        if (offset % 8 !== 0 || size % 4 !== 0) fail('A mapped range needs an offset multiple of 8 and a size multiple of 4');
        if (offset < mapping.offset || offset + size > mapping.offset + mapping.size) fail('The range is outside the mapping');
        for (let index = 0; index < mapping.ranges.length; index++) {
            const range = mapping.ranges[index];
            if (offset < range.offset + range.size && range.offset < offset + size) fail('The range overlaps an earlier mapped range');
        }
        // A read mapping starts at the mapped offset; remembered contents at 0.
        const start = offset - (mapping.mode === GPU_MAP_READ ? mapping.offset : 0);
        const source = mapping.bytes;
        let data;
        if (source && mapping.mode === GPU_MAP_READ && start === 0 && canvasPrivateByteLength(source) === size &&
            canvasPrivateOffset(source) === 0 && canvasPrivateBuffer(source).byteLength === size) {
            // One range usually covers the whole mapping: hand over its memory.
            data = canvasPrivateBuffer(source);
        } else {
            data = new GpuArrayBuffer(size);
            if (source && size) gpuBytesSet(new GpuBytes(data),
                new GpuBytes(canvasPrivateBuffer(source), canvasPrivateOffset(source) + start, size));
        }
        // Only unmap() may detach mapped memory, not a page's postMessage().
        host('arrayBufferLock', data, true);
        gpuPush(mapping.ranges, {offset, size, data});
        return data;
    });

    /// Detach author views; for writes, first collect what they contain.
    const gpuFinishMapping = (buffer, discard) => {
        const mapping = buffer.mapping;
        if (!mapping) return;
        gpuMapping(buffer, null);
        const written = [], ranges = [];
        let total = 0;
        for (let index = 0; index < mapping.ranges.length; index++) {
            const range = mapping.ranges[index];
            // Transferring both detaches the author's buffer and keeps its bytes.
            host('arrayBufferLock', range.data, false);
            const data = gpuTransfer(range.data);
            if (discard || mapping.mode !== GPU_MAP_WRITE || data.byteLength !== range.size || range.size === 0) continue;
            gpuPush(written, new GpuBytes(data));
            gpuPush(ranges, [range.offset, range.size]);
            total += range.size;
        }
        if (ranges.length === 0) return;
        let bytes = written[0];
        if (written.length > 1) {
            bytes = new GpuBytes(total);
            for (let index = 0, at = 0; index < written.length; at += ranges[index][1], index++)
                gpuBytesSet(bytes, written[index], at);
        }
        if (buffer.usage & GPU_MAP_WRITE) {
            buffer.contents ??= new GpuBytes(buffer.size);
            for (let index = 0; index < written.length; index++)
                gpuBytesSet(buffer.contents, written[index], ranges[index][0]);
        }
        gpuPost({op:'writeMapped', buffer:buffer.id, ranges}, bytes);
    };
    const gpuUnmap = (buffer, discard = false) => {
        if (buffer.mapState === 'unmapped') return;
        if (buffer.pending) {
            const request = buffer.pending;
            buffer.pending = 0;
            buffer.mapState = 'unmapped';
            gpuAbandon(request, new GpuDOMException('The buffer was unmapped before mapping finished', 'AbortError'));
        }
        gpuFinishMapping(buffer, discard);
        gpuPost({op:'unmapBuffer', buffer:buffer.id});
    };
    const gpuUnmapDevice = device => {
        const buffers = gpuMapped.get(device);
        if (buffers) canvasPrivateSetEach(buffers, buffer => gpuUnmap(buffer, true));
    };
    gpuMethod(gpuBufferPrototype, 'GPUBuffer', 'unmap', 0, buffer => gpuUnmap(buffer));
    gpuMethod(gpuBufferPrototype, 'GPUBuffer', 'destroy', 0, buffer => {
        gpuUnmap(buffer, true);
        buffer.contents = null;
        gpuPost({op:'destroy', id:buffer.id});
    });
