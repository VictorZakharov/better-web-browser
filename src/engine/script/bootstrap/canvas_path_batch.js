    // Solid source-over paths and rectangles wait here and are painted together. A
    // texture made of thousands of short strokes then crosses to native code a few
    // times, and the native side can prepare many shapes at once. The order of
    // painting is the order of the calls: reading or replacing the bitmap
    // (`state.pixels`) and painting it in another way both flush what waits first.
    const CANVAS_BATCH_PATHS = 256, CANVAS_BATCH_NUMBERS = 22;
    const CANVAS_BATCH_GEOMETRY = 32768, CANVAS_BATCH_PIXELS = 1024 * 1024;
    // Longer paths keep the general painter and its fallback for huge outlines.
    const CANVAS_BATCH_POINTS = 512, CANVAS_BATCH_CLIPS = 16;
    const canvasBatchHost = __hostCall;
    const canvasBatchApply = Reflect.apply;
    const canvasBatchAbs = Math.abs;
    let canvasBatchNumbers = null, canvasBatchGeometry = null;
    let canvasBatchState = null, canvasBatchClips = [], canvasBatchCount = 0;
    let canvasBatchUsed = 0, canvasBatchArea = 0;
    const canvasFlushPaths = () => {
        if (!canvasBatchCount) return;
        const state = canvasBatchState, clips = canvasBatchClips, count = canvasBatchCount;
        const used = canvasBatchUsed;
        canvasBatchState = null; canvasBatchClips = []; canvasBatchCount = 0;
        canvasBatchUsed = 0; canvasBatchArea = 0;
        const args = ['canvasPaintPaths', state.bitmap, state.width, state.height,
            canvasBatchNumbers, count, canvasBatchGeometry, used];
        for (let index = 0; index < clips.length; index++) args[index + 8] = clips[index];
        if (canvasBatchApply(canvasBatchHost, undefined, args)) { state.queued = true; state.tidy = null; }
    };
    const canvasBatchAccepts = (drawing, style) =>
        style.channels && !canvasIsGradient(style) && !canvasIsPattern(style) &&
        drawing.compositeOperation === 'source-over';
    // Whether the native rasterizer takes every path inside the point limits.
    const canvasPenIsCertain = (drawing, fill) => {
        if (fill) return true;
        const [a, b, c, d, e, f] = drawing.transform;
        // The native stroker declines numbers outside these limits. Such a stroke
        // must reach the general painter, which has a fallback.
        return !drawing.lineDash.length && drawing.lineWidth >= 1e-3 && drawing.lineWidth <= 4096 &&
            drawing.miterLimit >= 1 && drawing.miterLimit <= 64 && canvasBatchAbs(a * d - b * c) >= 1e-3 &&
            canvasBatchAbs(a) <= 64 && canvasBatchAbs(b) <= 64 && canvasBatchAbs(c) <= 64 &&
            canvasBatchAbs(d) <= 64 && canvasBatchAbs(e) <= 16384 && canvasBatchAbs(f) <= 16384;
    };
    const canvasBatchMakeRoom = (state, area, clip) => {
        if (canvasBatchCount && (canvasBatchState !== state ||
            canvasBatchCount === CANVAS_BATCH_PATHS || canvasBatchArea + area > CANVAS_BATCH_PIXELS ||
            canvasBatchUsed + 4 * CANVAS_BATCH_POINTS > CANVAS_BATCH_GEOMETRY ||
            clip && canvasBatchClips.length === CANVAS_BATCH_CLIPS)) canvasFlushPaths();
        if (canvasBatchNumbers) return;
        canvasBatchNumbers = new Float64Array(CANVAS_BATCH_PATHS * CANVAS_BATCH_NUMBERS);
        canvasBatchGeometry = new Float64Array(CANVAS_BATCH_GEOMETRY);
    };
    const canvasBatchAdd = (state, left, top, width, height, channels, opacity, clip) => {
        const clips = canvasBatchClips, numbers = canvasBatchNumbers;
        const base = canvasBatchCount * CANVAS_BATCH_NUMBERS;
        if (clip && clips[clips.length - 1] !== clip) clips[clips.length] = clip;
        numbers[base] = left; numbers[base + 1] = top;
        numbers[base + 2] = width; numbers[base + 3] = height;
        for (let index = 0; index < 4; index++) numbers[base + 4 + index] = channels[index];
        numbers[base + 8] = opacity;
        numbers[base + 9] = clip ? clips.length : 0;
        canvasBatchState = state; canvasBatchArea += width * height; canvasBatchCount++;
    };
    // `inverse` undoes the painting transform for a stroke; null keeps the points.
    const canvasQueuePath = (context, state, path, style, left, top, right, bottom,
        fill, rule, inverse) => {
        const drawing = canvasDrawingState(context), parts = path.subpaths;
        const width = right - left, height = bottom - top, area = width * height;
        if (path.pointCount > CANVAS_BATCH_POINTS || parts.length > CANVAS_BATCH_POINTS ||
            area > MAX_CANVAS_PIXELS || !canvasBatchAccepts(drawing, style) ||
            !canvasPenIsCertain(drawing, fill)) return false;
        const clip = drawing.clipBits || null;
        canvasBatchMakeRoom(state, area, clip);
        // Each part is its point count, a closed flag and then its coordinates.
        const geometry = canvasBatchGeometry;
        let used = canvasBatchUsed;
        for (let index = 0; index < parts.length; index++) {
            const part = parts[index], points = part.points;
            geometry[used++] = points.length; geometry[used++] = part.closed ? 1 : 0;
            for (let at = 0; at < points.length; at++) {
                let x = points[at][0], y = points[at][1];
                if (inverse) {
                    const pointX = inverse[0] * x + inverse[2] * y + inverse[4];
                    y = inverse[1] * x + inverse[3] * y + inverse[5]; x = pointX;
                }
                if (!(canvasBatchAbs(x) <= 16384 && canvasBatchAbs(y) <= 16384)) return false;
                geometry[used++] = x; geometry[used++] = y;
            }
        }
        const numbers = canvasBatchNumbers, base = canvasBatchCount * CANVAS_BATCH_NUMBERS;
        const cap = drawing.lineCap, join = drawing.lineJoin, transform = drawing.transform;
        numbers[base + 10] = used - canvasBatchUsed;
        numbers[base + 11] = fill ? (rule === 'evenodd' ? 1 : 0) : 2;
        numbers[base + 12] = fill ? 0 : drawing.lineWidth;
        numbers[base + 13] = fill ? 0 : drawing.miterLimit;
        numbers[base + 14] = fill || cap === 'butt' ? 0 : cap === 'round' ? 1 : 2;
        numbers[base + 15] = fill || join === 'miter' ? 0 : join === 'round' ? 1 : 2;
        for (let index = 0; index < 6; index++) numbers[base + 16 + index] = fill ? 0 : transform[index];
        canvasBatchUsed = used;
        canvasBatchAdd(state, left, top, width, height, style.channels, drawing.globalAlpha, clip);
        return true;
    };
    // A rectangle of whole pixels: painted source-over, or its bytes replaced. One whose
    // `edges` (left, top, right, bottom) lie inside pixels is painted source-over.
    const canvasQueueRect = (state, channels, opacity, clip, replace, left, top, right, bottom,
        edges = null) => {
        const width = right - left, height = bottom - top;
        if (!(width > 0 && height > 0)) return;
        canvasBatchMakeRoom(state, width * height, clip);
        const base = canvasBatchCount * CANVAS_BATCH_NUMBERS;
        canvasBatchNumbers[base + 10] = 0;
        canvasBatchNumbers[base + 11] = edges ? 5 : replace ? 4 : 3;
        if (edges) for (let index = 0; index < 4; index++) canvasBatchNumbers[base + 12 + index] = edges[index];
        canvasBatchAdd(state, left, top, width, height, channels, opacity, clip);
    };
