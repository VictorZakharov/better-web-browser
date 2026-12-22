    const gpuWords = text => text.trim().split(/\s+/);
    const gpuFeatureNames = gpuWords(`core-features-and-limits depth-clip-control depth32float-stencil8
        texture-compression-bc texture-compression-bc-sliced-3d texture-compression-etc2
        texture-compression-astc texture-compression-astc-sliced-3d timestamp-query
        indirect-first-instance shader-f16 rg11b10ufloat-renderable bgra8unorm-storage
        float32-filterable float32-blendable clip-distances dual-source-blending subgroups
        texture-formats-tier1 texture-formats-tier2 primitive-index texture-component-swizzle
        subgroup-size-control texture-compression-unaligned atomic-vec2u-min-max`);
    const gpuFeatureName = gpuEnum('GPUFeatureName', gpuFeatureNames);
    // The language extensions naga accepts in a `requires` directive.
    const gpuWgslFeatures = gpuWords(`readonly_and_readwrite_storage_textures
        packed_4x8_integer_dot_product pointer_composite_access immediate_address_space
        texture_and_sampler_let`);
    // Formats that exist only with a feature. Using one without it throws.
    // https://gpuweb.github.io/gpuweb/#validate-texture-format-required-features
    const gpuFormatFeatures = gpuCreate(null);
    const gpuGatedFormats = (feature, formats) => {
        for (const format of formats) gpuFormatFeatures[format] = feature;
        return formats;
    };
    const gpuSrgbPairs = names => names.flatMap(name => [name, `${name}-srgb`]);
    const gpuFormatNames = [
        ...gpuWords(`r8unorm r8snorm r8uint r8sint r16uint r16sint r16float rg8unorm rg8snorm rg8uint
            rg8sint r32uint r32sint r32float rg16uint rg16sint rg16float rgba8unorm rgba8unorm-srgb
            rgba8snorm rgba8uint rgba8sint bgra8unorm bgra8unorm-srgb rgb9e5ufloat rgb10a2uint
            rgb10a2unorm rg11b10ufloat rg32uint rg32sint rg32float rgba16uint rgba16sint rgba16float
            rgba32uint rgba32sint rgba32float stencil8 depth16unorm depth24plus depth24plus-stencil8
            depth32float`),
        ...gpuGatedFormats('texture-formats-tier1',
            gpuWords('r16unorm r16snorm rg16unorm rg16snorm rgba16unorm rgba16snorm')),
        ...gpuGatedFormats('depth32float-stencil8', ['depth32float-stencil8']),
        ...gpuGatedFormats('texture-compression-bc', [
            ...gpuSrgbPairs(['bc1-rgba-unorm', 'bc2-rgba-unorm', 'bc3-rgba-unorm', 'bc7-rgba-unorm']),
            ...gpuWords('bc4-r-unorm bc4-r-snorm bc5-rg-unorm bc5-rg-snorm bc6h-rgb-ufloat bc6h-rgb-float')]),
        ...gpuGatedFormats('texture-compression-etc2', [
            ...gpuSrgbPairs(['etc2-rgb8unorm', 'etc2-rgb8a1unorm', 'etc2-rgba8unorm']),
            ...gpuWords('eac-r11unorm eac-r11snorm eac-rg11unorm eac-rg11snorm')]),
        ...gpuGatedFormats('texture-compression-astc', gpuSrgbPairs(gpuWords(
            '4x4 5x4 5x5 6x5 6x6 8x5 8x6 8x8 10x5 10x6 10x8 10x10 12x10 12x12').map(size => `astc-${size}-unorm`)))
    ];
    const gpuTextureFormat = gpuEnum('GPUTextureFormat', gpuFormatNames);
    const gpuTextureDimension = gpuEnum('GPUTextureDimension', ['1d', '2d', '3d']);
    const gpuViewDimension = gpuEnum('GPUTextureViewDimension', ['1d', '2d', '2d-array', 'cube', 'cube-array', '3d']);
    const gpuTextureAspect = gpuEnum('GPUTextureAspect', ['all', 'stencil-only', 'depth-only']);
    const gpuPowerPreference = gpuEnum('GPUPowerPreference', ['low-power', 'high-performance']);
    const gpuAddressMode = gpuEnum('GPUAddressMode', ['clamp-to-edge', 'repeat', 'mirror-repeat']);
    const gpuFilterMode = gpuEnum('GPUFilterMode', ['nearest', 'linear']);
    const gpuCompare = gpuEnum('GPUCompareFunction',
        ['never', 'less', 'equal', 'less-equal', 'greater', 'not-equal', 'greater-equal', 'always']);
    const gpuColorSpace = gpuEnum('PredefinedColorSpace', ['srgb', 'display-p3']);
    const gpuIndexFormat = gpuEnum('GPUIndexFormat', ['uint16', 'uint32']);
    const gpuQueryType = gpuEnum('GPUQueryType', ['occlusion', 'timestamp']);
    const gpuErrorFilter = gpuEnum('GPUErrorFilter', ['validation', 'out-of-memory', 'internal']);
    const gpuBlendFactor = gpuEnum('GPUBlendFactor', gpuWords(`zero one src one-minus-src src-alpha
        one-minus-src-alpha dst one-minus-dst dst-alpha one-minus-dst-alpha src-alpha-saturated constant
        one-minus-constant src1 one-minus-src1 src1-alpha one-minus-src1-alpha`));
    const gpuBlendOperation = gpuEnum('GPUBlendOperation', ['add', 'subtract', 'reverse-subtract', 'min', 'max']);
    const gpuStencilOperation = gpuEnum('GPUStencilOperation', gpuWords(`keep zero replace invert
        increment-clamp decrement-clamp increment-wrap decrement-wrap`));
    const gpuVertexFormat = gpuEnum('GPUVertexFormat', [
        ...['uint8', 'sint8', 'unorm8', 'snorm8', 'uint16', 'sint16', 'unorm16', 'snorm16', 'float16']
            .flatMap(type => [type, `${type}x2`, `${type}x4`]),
        ...['float32', 'uint32', 'sint32'].flatMap(type => [type, `${type}x2`, `${type}x3`, `${type}x4`]),
        'unorm10-10-10-2', 'unorm8x4-bgra' // No "snorm10-10-10-2": Direct3D 12 and wgpu lack it.
    ]);

    const gpuNamespaces = {
        GPUBufferUsage: {MAP_READ:1, MAP_WRITE:2, COPY_SRC:4, COPY_DST:8, INDEX:16, VERTEX:32, UNIFORM:64,
            STORAGE:128, INDIRECT:256, QUERY_RESOLVE:512},
        GPUMapMode: {READ:1, WRITE:2},
        GPUTextureUsage: {COPY_SRC:1, COPY_DST:2, TEXTURE_BINDING:4, STORAGE_BINDING:8, RENDER_ATTACHMENT:16,
            TRANSIENT_ATTACHMENT:32},
        GPUShaderStage: {VERTEX:1, FRAGMENT:2, COMPUTE:4},
        GPUColorWrite: {RED:1, GREEN:2, BLUE:4, ALPHA:8, ALL:15}
    };
