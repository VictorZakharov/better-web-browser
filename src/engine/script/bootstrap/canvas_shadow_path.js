    // Reuse the same clipped bitmap bounds and tiny-skia request as ordinary
    // path painting. Filters and patterns keep the existing source-layer path.
    const canvasPaintShadowPath = (context, draw, args, state) => {
        if (draw !== canvasOriginalFill && draw !== canvasOriginalStroke) return false;
        const drawing = canvasDrawingState(context), fill = draw === canvasOriginalFill;
        const style = fill ? drawing.fill : drawing.stroke;
        const gradient = canvasIsGradient(style) ? canvasGradientGet(canvasGradientStates, style) : null;
        if (gradient ? !gradient.stops.length || gradient.stops.length > 256 : !style.channels) return false;
        const path = canvasPathArgument(context, args[0]);
        const inverse = matrixInverse2D(drawing.transform);
        if (!inverse && (!fill || gradient)) return false;
        const [a,b,c,d] = drawing.transform;
        const scale = canvasPrivateMath.max(canvasPrivateMath.hypot(a,c),canvasPrivateMath.hypot(b,d));
        const inset = fill ? 0 : drawing.lineWidth/2*scale*
            (drawing.lineJoin === 'miter' ? drawing.miterLimit : 1)+1;
        const [left,top,right,bottom] = canvasPixelBounds(path,state,inset);
        if (!(left<right && top<bottom)) return false;
        const source = fill ? path : transformCanvasPath(path,inverse);
        const request = fill ? canvasRasterStringify({width:right-left,height:bottom-top,left,top,
            rule:canvasFillRule(canvasPathData.has(args[0]) ? args[1] : args[0]),
            parts:path.subpaths.map(part=>({points:part.points,closed:!!part.closed}))}) :
            canvasNativeStrokeRequest(context,source,right-left,bottom-top,left,top);
        const rest = [drawing.clipBits || null,state.width,state.height,
            drawing.shadowBlur,drawing.shadowOffsetX,drawing.shadowOffsetY,
            canvasPrivateColorBytes(drawing.shadowColor.channels),canvasBitmapIsOpaque(state.bitmap),
            fill ? 'fill' : 'stroke',gradient ? canvasGradientRequest(context,gradient,left,top,right-left,bottom-top) :
                style.channels,drawing.globalAlpha];
        // The painter applies the operator itself, to the whole bitmap.
        if (canvasPathIsCertain(drawing,source,fill) &&
            canvasPaintLater(state,0,0,state.width,state.height,'source-over',
                ['canvasPaintShadowPath',null,request,drawing.compositeOperation,...rest])) return true;
        const painted = canvasCompositeLayerHost('canvasPaintShadowPath',state.pixels,request,
            drawing.compositeOperation,...rest);
        if (!painted || canvasPixelLength(painted)!==canvasPrivateCount(state.pixels)) return false;
        copyCanvasPixelRow(state.pixels,0,painted,0,canvasPrivateCount(state.pixels));
        return true;
    };
