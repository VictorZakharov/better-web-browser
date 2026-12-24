    // Native painters that the script does not wait for. The paint joins a tape in
    // call order and sets `state.queued`; reading `state.pixels` settles the bitmap. A painter that could decline is called at once instead, because
    // the script then has to paint the shape another way.
    const canvasLaterHost = __hostCall, canvasLaterApply = Reflect.apply,
        canvasLaterMin = Math.min, canvasLaterMax = Math.max;
    const canvasSettle = state => {
        if (canvasBatchState === state) canvasFlushPaths();
        state.tidy = null;
        if (!state.queued) return;
        state.queued = false;
        canvasLaterHost('canvasSettle', state.bitmap);
    };
    // `state.tidy` is set while only this rectangle of the bitmap can have colour in fully
    // transparent pixels. It holds until anything but another word may have changed the bitmap.
    // `args` are the painter's, with null in place of the region's pixels.
    const canvasPaintLater = (state, left, top, right, bottom, operator, args) => {
        if (!state.bitmap) return false;
        if (canvasBatchState === state) canvasFlushPaths();
        const all = ['canvasPaintLater', state.bitmap, state.width, state.height,
            left, top, right, bottom, operator, canvasBitmapIsOpaque(state.bitmap)];
        const first = all.length;
        for (let index = 0; index < args.length; index++) all[first + index] = args[index];
        if (!canvasLaterApply(canvasLaterHost, undefined, all)) return false;
        state.queued = true;
        const tidy = state.tidy;
        // A shadow's region is that of its shape, which it reaches beyond.
        if (tidy) state.tidy = args[0] === 'canvasPaintShadowPath' ? null :
            [canvasLaterMin(tidy[0], left), canvasLaterMin(tidy[1], top),
                canvasLaterMax(tidy[2], right), canvasLaterMax(tidy[3], bottom)];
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
