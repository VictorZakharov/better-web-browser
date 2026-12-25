    // Filter input is an infinite transparent image. Cropping the source at the
    // canvas edge first loses off-canvas ink that a blur or offset brings back.
    // Use a bounded halo and crop only after filters and the separate shadow.
    const canvasFilterHalo = settings => {
        let halo = 0;
        for (let index = 0; index < settings.filterOperations.length; index++) {
            const {name, value} = settings.filterOperations[index];
            if (name === 'blur' && value >= 0.01) halo += canvasPrivateMath.ceil(value * 4) + 2;
            if (name === 'drop-shadow') halo += canvasPrivateMath.ceil(canvasPrivateMath.max(canvasPrivateMath.abs(value.x),
                canvasPrivateMath.abs(value.y))) + (value.blur >= 0.01 ? canvasPrivateMath.ceil(value.blur * 4) + 2 : 0);
        }
        if (halo && settings.shadowColor.channels[3]) halo +=
            canvasPrivateMath.ceil(canvasPrivateMath.max(canvasPrivateMath.abs(settings.shadowOffsetX), canvasPrivateMath.abs(settings.shadowOffsetY))) +
            canvasPrivateMath.ceil(settings.shadowBlur * 2) + 2;
        return halo;
    };
    const canvasFilterCrop = (pixels, width, height, halo, originalWidth, originalHeight) => {
        if (!halo) return pixels;
        const result = new canvasPrivatePixelArray(originalWidth * originalHeight * 4);
        for (let y = 0; y < originalHeight; y++) {
            const start = ((y + halo) * width + halo) * 4;
            copyCanvasPixelRow(result, y * originalWidth * 4, pixels, start, originalWidth * 4);
        }
        return result;
    };
    // The pixels of the bitmap that a rectangle or an image can reach, or null when that is not
    // simple to tell or is nothing.
    const canvasDrawBounds = (context, draw, args, state) => {
        const image = draw === canvasOriginalDrawImage;
        if (!image && draw !== canvasOriginalFillRect) return null;
        let [x, y, width, height] = args;
        if (image) {
            // A canvas drawn into itself has to be copied first.
            if (args[0] === context.canvas || !canvasImageSourceUsable(args[0])) return null;
            const at = args.length === 9 ? 5 : 1;
            x = args[at]; y = args[at + 1]; width = args[at + 2]; height = args[at + 3];
            if (args.length === 3) ({width, height} = imageSourceSnapshot(args[0], false, true, false));
        }
        const bounds = canvasTransformedBounds(canvasDrawingState(context).transform, x, y, width, height, state);
        return bounds && bounds[0] < bounds[2] && bounds[1] < bounds[3] ? bounds : null;
    };
    // Filters that work on each pixel alone need only the pixels that the drawing covers: it is
    // painted and filtered in a layer of that size, which is then drawn as an image. Returns
    // false, with nothing painted, for what needs a layer as large as the canvas.
    const canvasPaintColorFiltered = (context, draw, args, state) => {
        const settings = canvasDrawingState(context), operations = settings.filterOperations;
        // Drawing an image does not know of canvases without alpha, which matters to other operators.
        if (settings.compositeOperation !== 'source-over' && canvasBitmapIsOpaque(state.bitmap)) return false;
        for (let index = 0; index < operations.length; index++)
            if (operations[index].name === 'blur' || operations[index].name === 'drop-shadow') return false;
        const bounds = canvasDrawBounds(context, draw, args, state);
        if (!bounds) return false;
        const [left, top, right, bottom] = bounds, layerWidth = right - left, layerHeight = bottom - top;
        const {transform, clipBits, compositeOperation, globalAlpha, imageSmoothingEnabled} = settings;
        const {bitmap, width, height} = state;
        if (canvasBatchState === state) canvasFlushPaths();
        // What waits for the canvas goes on waiting while the layer has its place.
        const {queued, tidy} = state;
        let layer = new canvasPrivatePixelArray(layerWidth * layerHeight * 4), painted = true;
        state.bitmap = layer; state.queued = false; state.tidy = null;
        state.width = layerWidth; state.height = layerHeight;
        settings.transform = matrixMultiply2D([1,0,0,1,-left,-top], transform);
        settings.clipBits = null;
        settings.compositeOperation = 'source-over';
        try {
            if (draw === canvasOriginalDrawImage) painted = canvasPrivateApply(paintCanvasImage, context, args);
            else canvasPrivateApply(draw, context, args);
            layer = state.pixels;
        } finally {
            state.bitmap = bitmap; state.queued = queued; state.tidy = tidy;
            state.width = width; state.height = height;
            settings.transform = transform; settings.clipBits = clipBits;
            settings.compositeOperation = compositeOperation;
        }
        if (!painted) return true;
        layer = applyCanvasFilters(layer, layerWidth, layerHeight, operations);
        settings.transform = [1,0,0,1,0,0]; settings.globalAlpha = 1; settings.imageSmoothingEnabled = false;
        try {
            canvasPrivateApply(paintCanvasImage, context, [makeImageBitmap(layerWidth, layerHeight, layer), left, top]);
        } finally {
            settings.transform = transform; settings.globalAlpha = globalAlpha;
            settings.imageSmoothingEnabled = imageSmoothingEnabled;
        }
        return true;
    };
