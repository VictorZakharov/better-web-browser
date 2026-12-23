    // Geometry and painting stay separate. Bounded shaders batch;
    // unsupported patterns retain the scalar path.
    const canvasSolidMaskHost = __hostCall;
    const canvasPaintSolidMask = (context, state, mask, style, left, top, right, bottom) => {
        const width = right - left, height = bottom - top, pixels = width * height;
        if (canvasIsGradient(style))
            return canvasPaintGradientMask(context, state, mask, style, left, top, right, bottom);
        if (canvasIsPattern(style))
            return canvasPaintPatternMask(context, state, mask, style, left, top, right, bottom);
        if (pixels < 256 || pixels > MAX_CANVAS_PIXELS ||
            canvasIsGradient(style) || canvasIsPattern(style) ||
            !style.channels ||
            mask !== null && canvasPixelLength(mask) !== pixels) return false;
        const drawing = canvasDrawingState(context), operator = drawing.compositeOperation;
        if (mask === null && operator === 'source-over') {
            canvasQueueRect(state, style.channels, drawing.globalAlpha, drawing.clipBits || null, false,
                left, top, right, bottom);
            return true;
        }
        if (mask === null && canvasPaintLater(state, left, top, right, bottom, operator,
            ['canvasPaintSolidMask', null, null, style.channels, drawing.globalAlpha,
                drawing.clipBits || null, state.width, state.height, left, top, width, height])) return true;
        return paintCanvasRegion(state, left, top, right, bottom,
            region => canvasSolidMaskHost('canvasPaintSolidMask', mask, region,
            style.channels, canvasDrawingState(context).globalAlpha,
            canvasDrawingState(context).clipBits || null,state.width,state.height,left,top,width,height),
            canvasDrawingState(context).compositeOperation);
    };
