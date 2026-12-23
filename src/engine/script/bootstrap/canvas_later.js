    // Native painters that the script does not wait for. The paint joins a tape in
    // call order, and `state.queued` is its number there; reading `state.pixels`
    // settles it. A painter that could decline is called at once instead, because
    // the script then has to paint the shape another way.
    const canvasLaterHost = __hostCall, canvasLaterApply = Reflect.apply;
    const canvasSettle = state => {
        if (canvasBatchState === state) canvasFlushPaths();
        if (!state.queued) return;
        const number = state.queued;
        state.queued = 0;
        canvasLaterHost('canvasSettle', number);
    };
    // `args` are the painter's, with null in place of the region's pixels.
    const canvasPaintLater = (state, left, top, right, bottom, operator, args) => {
        if (!state.bitmap) return false;
        if (canvasBatchState === state) canvasFlushPaths();
        const all = ['canvasPaintLater', state.bitmap, state.width, state.height,
            left, top, right, bottom, operator, canvasBitmapIsOpaque(state.bitmap)];
        const first = all.length;
        for (let index = 0; index < args.length; index++) all[first + index] = args[index];
        const number = canvasLaterApply(canvasLaterHost, undefined, all);
        if (!number) return false;
        state.queued = number;
        return true;
    };
    // Whether the native rasterizer takes this path, given in the pen's coordinates.
    const canvasPathIsCertain = (drawing, path, fill) => {
        const parts = path.subpaths;
        if (path.pointCount > CANVAS_BATCH_POINTS || parts.length > CANVAS_BATCH_POINTS ||
            !canvasPenIsCertain(drawing, fill)) return false;
        for (let index = 0; index < parts.length; index++) {
            const points = parts[index].points;
            for (let at = 0; at < points.length; at++)
                if (!(canvasBatchAbs(points[at][0]) <= 16384 && canvasBatchAbs(points[at][1]) <= 16384))
                    return false;
        }
        return true;
    };
