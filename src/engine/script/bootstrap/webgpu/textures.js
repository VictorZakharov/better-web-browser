    // https://gpuweb.github.io/gpuweb/#gputexture
    const gpuTexturePrototype = gpuInterface('GPUTexture');
    gpuLabel(gpuTexturePrototype, 'GPUTexture');
    gpuGetters(gpuTexturePrototype, 'GPUTexture', ['width', 'height', 'depthOrArrayLayers', 'mipLevelCount',
        'sampleCount', 'dimension', 'format', 'usage', 'textureBindingViewDimension']);
    const gpuTextureDescriptor = gpuDictionary('GPUTextureDescriptor', [
        ['size', gpuExtent, gpuRequired], ['mipLevelCount', gpuU32, 1], ['sampleCount', gpuU32, 1],
        ['dimension', gpuTextureDimension, '2d'], ['format', gpuTextureFormat, gpuRequired],
        ['usage', gpuU32, gpuRequired], ['viewFormats', gpuSequence(gpuTextureFormat), () => []],
        ['textureBindingViewDimension', gpuViewDimension]], gpuLabelled);
    const gpuTextureFields = descriptor => ({
        width:descriptor.size[0], height:descriptor.size[1], depthOrArrayLayers:descriptor.size[2],
        mipLevelCount:descriptor.mipLevelCount, sampleCount:descriptor.sampleCount, dimension:descriptor.dimension,
        format:descriptor.format, usage:descriptor.usage,
        // Only compatibility-mode devices reflect the descriptor's value.
        textureBindingViewDimension:undefined
    });
    gpuFactory('createTexture', 'GPUTexture', gpuTextureDescriptor, (device, descriptor) => {
        gpuCheckFormat(device, descriptor.format);
        gpuCheckFormats(device, descriptor.viewFormats);
        return gpuTextureFields(descriptor);
    });
    gpuMethod(gpuTexturePrototype, 'GPUTexture', 'destroy', 0, texture => gpuPost({op:'destroy', id:texture.id}));

    const gpuViewPrototype = gpuInterface('GPUTextureView');
    gpuLabel(gpuViewPrototype, 'GPUTextureView');
    const gpuViewDescriptor = gpuDictionary('GPUTextureViewDescriptor', [
        ['format', gpuTextureFormat], ['dimension', gpuViewDimension], ['usage', gpuU32, 0],
        ['aspect', gpuTextureAspect, 'all'], ['baseMipLevel', gpuU32, 0], ['mipLevelCount', gpuU32],
        ['baseArrayLayer', gpuU32, 0], ['arrayLayerCount', gpuU32], ['swizzle', gpuString, 'rgba']], gpuLabelled);
    const gpuIsSwizzle = value => {
        for (let index = 0; index < value.length; index++)
            if (!gpuSwizzles[value[index]]) return false;
        return value.length === 4;
    };
    const gpuSwizzles = {__proto__:null, r:true, g:true, b:true, a:true, 0:true, 1:true};
    gpuMethod(gpuTexturePrototype, 'GPUTexture', 'createView', 0, (texture, descriptor) => {
        descriptor = gpuViewDescriptor(descriptor);
        gpuCheckFormat(texture.device, descriptor.format);
        if (!gpuIsSwizzle(descriptor.swizzle)) gpuFail(`"${descriptor.swizzle}" is not a texture component swizzle`);
        const {record, wrapper} = gpuNew('GPUTextureView', texture.device, descriptor.label);
        descriptor.op = 'createView';
        descriptor.texture = texture.id;
        descriptor.id = record.id;
        gpuPost(descriptor);
        return wrapper;
    });

    const gpuSamplerPrototype = gpuInterface('GPUSampler');
    gpuLabel(gpuSamplerPrototype, 'GPUSampler');
    gpuFactory('createSampler', 'GPUSampler', gpuDictionary('GPUSamplerDescriptor', [
        ['addressModeU', gpuAddressMode, 'clamp-to-edge'], ['addressModeV', gpuAddressMode, 'clamp-to-edge'],
        ['addressModeW', gpuAddressMode, 'clamp-to-edge'], ['magFilter', gpuFilterMode, 'nearest'],
        ['minFilter', gpuFilterMode, 'nearest'], ['mipmapFilter', gpuFilterMode, 'nearest'],
        ['lodMinClamp', gpuF32, 0], ['lodMaxClamp', gpuF32, 32], ['compare', gpuCompare],
        ['maxAnisotropy', gpuClampU16, 1]], gpuLabelled), () => ({}), 0);

    const gpuQuerySetPrototype = gpuInterface('GPUQuerySet');
    gpuLabel(gpuQuerySetPrototype, 'GPUQuerySet');
    gpuGetter(gpuQuerySetPrototype, 'GPUQuerySet', 'type', record => record.kind);
    gpuGetters(gpuQuerySetPrototype, 'GPUQuerySet', ['count']);
    gpuFactory('createQuerySet', 'GPUQuerySet', gpuDictionary('GPUQuerySetDescriptor', [
        ['type', gpuQueryType, gpuRequired], ['count', gpuU32, gpuRequired]], gpuLabelled), (device, descriptor) => {
        if (descriptor.type === 'timestamp' && !webGpuSetHas(device.featureNames, 'timestamp-query'))
            gpuFail('Timestamp queries require the "timestamp-query" feature');
        return {kind:descriptor.type, count:descriptor.count};
    });
    gpuMethod(gpuQuerySetPrototype, 'GPUQuerySet', 'destroy', 0, querySet => gpuPost({op:'destroy', id:querySet.id}));

    gpuLabel(gpuInterface('GPUExternalTexture'), 'GPUExternalTexture');
