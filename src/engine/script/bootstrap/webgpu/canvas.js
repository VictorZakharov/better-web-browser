    // https://gpuweb.github.io/gpuweb/#canvas-rendering
    //
    // The context's drawing buffer lives with the owner. `current` is the
    // texture handed out for this frame; presenting or resizing expires it.
    const gpuContextPrototype = gpuInterface('GPUCanvasContext');
    const gpuActiveContexts = new GpuSet();
    const gpuCanvasFormats = {__proto__:null, bgra8unorm:true, rgba8unorm:true, rgba16float:true};
    const gpuToneMapping = gpuDictionary('GPUCanvasToneMapping',
        [['mode', gpuEnum('GPUCanvasToneMappingMode', ['standard', 'extended']), 'standard']]);
    const gpuConfiguration = gpuDictionary('GPUCanvasConfiguration', [
        ['device', value => (gpuRecord(value, 'GPUDevice'), value), gpuRequired], ['format', gpuTextureFormat, gpuRequired],
        ['usage', gpuU32, 16], ['viewFormats', gpuSequence(gpuTextureFormat), () => []], ['colorSpace', gpuColorSpace, 'srgb'],
        ['toneMapping', gpuToneMapping, () => gpuToneMapping()],
        ['alphaMode', gpuEnum('GPUCanvasAlphaMode', ['opaque', 'premultiplied']), 'opaque']]);

    const gpuExpire = context => {
        if (!context.current) return;
        const id = gpuRecord(context.current, 'GPUTexture').id;
        context.current = null;
        canvasPrivateSetDelete(gpuActiveContexts, context);
        gpuPost({op:'destroy', id});
    };
    /// Post the configuration with the canvas's present size.
    const gpuApplyConfiguration = context => {
        const {device, format, usage, viewFormats, colorSpace, alphaMode} = context.configuration;
        const [width, height] = canvasOwnedDimensions(context.canvas);
        context.width = width;
        context.height = height;
        context.stale = false;
        context.drawn = false;
        gpuPost({op:'configureCanvas', canvas:context.id, device:gpuRecord(device, 'GPUDevice').id, width, height, format,
            usage, viewFormats, opaque:alphaMode === 'opaque', displayP3:colorSpace === 'display-p3'});
    };
    gpuGetters(gpuContextPrototype, 'GPUCanvasContext', ['canvas']);
    gpuMethod(gpuContextPrototype, 'GPUCanvasContext', 'configure', 1, (context, configuration) => {
        configuration = gpuConfiguration(configuration);
        const device = gpuRecord(configuration.device, 'GPUDevice');
        gpuCheckFormat(device, configuration.format);
        gpuCheckFormats(device, configuration.viewFormats);
        if (!gpuCanvasFormats[configuration.format])
            gpuFail(`"${configuration.format}" is not a supported canvas format`);
        if (configuration.usage & 32) gpuFail('A canvas texture cannot be a transient attachment');
        gpuExpire(context);
        context.configuration = configuration;
        // A descriptor createTexture() would refuse is also an error of
        // configure(). One texel runs the same checks as the whole canvas.
        const probe = gpuId(), limit = device.limitValues.maxTextureDimension2D;
        const [width, height] = canvasOwnedDimensions(context.canvas);
        const side = value => value > limit ? value : canvasPrivateMath.min(value, 1);
        gpuPost({op:'createTexture', device:device.id, id:probe, size:[side(width), side(height), 1], dimension:'2d', format:configuration.format,
            usage:configuration.usage, viewFormats:configuration.viewFormats});
        gpuPost({op:'release', ids:[probe]});
        gpuApplyConfiguration(context);
    });
    gpuMethod(gpuContextPrototype, 'GPUCanvasContext', 'unconfigure', 0, context => {
        gpuExpire(context);
        if (context.configuration) gpuPost({op:'unconfigureCanvas', canvas:context.id});
        context.configuration = null;
        context.drawn = false;
        dirtyWebGpuCanvas(context.canvas);
    });
    gpuMethod(gpuContextPrototype, 'GPUCanvasContext', 'getConfiguration', 0, context => {
        const configuration = context.configuration;
        if (!configuration) return null;
        const {device, format, usage, viewFormats, colorSpace, toneMapping, alphaMode} = configuration;
        return {device, format, usage, viewFormats:[...viewFormats], colorSpace, toneMapping:{mode:toneMapping.mode}, alphaMode};
    });
    gpuMethod(gpuContextPrototype, 'GPUCanvasContext', 'getCurrentTexture', 0, context => {
        const configuration = context.configuration;
        if (!configuration) throw new GpuDOMException('The canvas context is not configured', 'InvalidStateError');
        if (context.current) return context.current;
        if (context.stale) gpuApplyConfiguration(context);
        // Stay at most a few frames ahead of the GPU.
        if (context.presented) host('webGpuPace', context.id);
        const {format, usage} = configuration;
        const {record, wrapper} = gpuNew('GPUTexture', gpuRecord(configuration.device, 'GPUDevice'), '', gpuTextureFields(
            {size:[context.width, context.height, 1], mipLevelCount:1, sampleCount:1, dimension:'2d', format, usage}));
        gpuPost({op:'currentTexture', canvas:context.id, id:record.id});
        context.current = wrapper;
        context.drawn = true;
        canvasPrivateSetAdd(gpuActiveContexts, context);
        if (!dirtyWebGpuCanvas(context.canvas)) gpuScheduleExpiry();
        return wrapper;
    });

    // Workers and detached canvases have no paint checkpoint. Their frame ends
    // after the window's animation frame callbacks, or in a later task about
    // one display refresh after it began.
    let gpuExpiryQueued = false;
    const gpuScheduleExpiry = () => {
        if (gpuExpiryQueued) return;
        gpuExpiryQueued = true;
        queueWebGpuTask(() => { gpuExpiryQueued = false; gpuEndFrames(); }, 16);
    };
    endWebGpuFrames = () => { if (gpuExpiryQueued) gpuEndFrames(); };
    const gpuPresent = context => {
        if (!context.current) return false;
        context.current = null;
        canvasPrivateSetDelete(gpuActiveContexts, context);
        context.presented = true;
        gpuPost({op:'presentCanvas', canvas:context.id});
        return true;
    };
    const gpuEndFrames = () => canvasPrivateSetEach(gpuActiveContexts, gpuPresent);

    const gpuContexts = webGlPrivateBrands();
    const gpuBlank = (state, context) => {
        const [width, height] = canvasOwnedDimensions(context.canvas);
        state.width = width;
        state.height = height;
        state.pixels = width * height <= MAX_CANVAS_PIXELS ? new canvasPrivatePixelArray(width * height * 4) : null;
    };
    webGpuCanvas = {
        create(canvas) {
            const context = {id:gpuId(), canvas, configuration:null, current:null, width:0, height:0, stale:false,
                drawn:false, presented:false};
            const wrapper = gpuWrap('GPUCanvasContext', context);
            gpuContexts.set(wrapper, context);
            return wrapper;
        },
        /// Width or height was assigned: drop the image, keep the configuration.
        reset(state) {
            const context = gpuContexts.get(state.context);
            if (!context) return;
            gpuExpire(context);
            context.stale = true;
            context.drawn = false;
        },
        /// Fill `state.pixels` for drawImage, toBlob and other CPU readers.
        synchronize(state) {
            const context = gpuContexts.get(state.context);
            if (!context) return;
            const snapshot = context.drawn ? host('webGpuSnapshot', context.id) : null;
            if (!snapshot) { gpuBlank(state, context); return; }
            state.width = snapshot[0];
            state.height = snapshot[1];
            state.pixels = canvasPrivateView(snapshot[2], 0, canvasPrivateCount(snapshot[2]));
        },
        /// Present the finished frame and describe what the page may display.
        /// `pixels` asks for a bitmap instead of a shared GPU frame.
        paint(state, owner, pixels) {
            const context = gpuContexts.get(state.context);
            if (!context?.drawn) return null;
            gpuPresent(context);
            const metadata = host('canvasWebGpuPaintSnapshot', context.id, owner, pixels, state.width, state.height);
            return metadata ? gpuParse(metadata) : null;
        }
    };
