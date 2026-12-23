    // Direct WebGL calls.
    //
    // A game makes thousands of state changes and draws in a frame, nearly all with
    // arguments that already have their IDL types. Such a call is written straight into the
    // command packet. Anything else, be it a conversion, a wrong object, a lost context or a
    // full packet, takes the general method from the beginning: checking has no effects, so
    // nothing has happened by then.
    const webGlDirectKinds = 'uilbfo';
    const webGlDirectBuffer = Function.call.bind(webGl2TypedGetters.buffer);
    const webGlDirectResizable = Function.call.bind(webGlNumericResizable);
    const webGlDirectApply = Reflect.apply;
    const webGlDirectFround = Math.fround;
    const webGlDirectReplace = (prototype, name, create) => {
        const descriptor = Object.getOwnPropertyDescriptor(prototype, name);
        const code = webGlPacketCode(name);
        if (code === undefined) throw new Error('Not a packet operation: ' + name);
        const general = descriptor.value;
        const method = create(general, code, prototype === webGl2Prototype);
        Object.defineProperties(method, {name:{value:name}, length:{value:general.length}});
        Object.defineProperty(prototype, name, {...descriptor, value:method});
    };
    /// Whether a packet is open and holds `values` more. The general method opens and sends it.
    const webGlDirectRoom = (state, webgl2, values) => state !== undefined && !state.lost &&
        (!webgl2 || state.api === 'webgl2') && webGlPacketScheduled && webGlPacketCount > 0 &&
        webGlPacketCount < 127 && webGlPacketUsed + 4 + values <= webGlPacketCapacity;
    const webGlDirectCommit = (context, state, code, integers, floats) => {
        const start = webGlPacketUsed;
        webGlPacket[start] = code;
        webGlPacket[start + 1] = state.id;
        webGlPacket[start + 2] = integers;
        webGlPacket[start + 3] = floats;
        webGlPacketContexts[webGlPacketCount++] = context;
        webGlPacketUsed = start + 4 + integers + floats;
    };
    /// The driver name of an object usable in `context`, or -1.
    const webGlDirectObject = (context, state, value, type, nullable) => {
        if (value === null) return nullable ? 0 : -1;
        const object = webGlObjects.get(value);
        return object !== undefined && object.type === type && object.context === context &&
            object.epoch === state.epoch && !object.deleted ? object.id : -1;
    };
    // `signature` uses the letters of webGlScalar, and `o` for an object of `type`.
    const webGlDirectScalars = (prototypes, names, signature, type = '', nullable = false, draws = false) => {
        const kinds = [], arity = signature.length;
        let integers = 0;
        for (let index = 0; index < arity; index++) {
            kinds[index] = webGlDirectKinds.indexOf(signature[index]);
            if (signature[index] !== 'f') integers++;
        }
        for (const prototype of prototypes) for (const name of names.split(' '))
            webGlDirectReplace(prototype, name, (general, code, webgl2) => function(a, b, c, d, e, f) {
                const state = webGlContexts.get(this);
                if (arguments.length === arity && webGlDirectRoom(state, webgl2, arity)) {
                    const packet = webGlPacket;
                    let integer = webGlPacketUsed + 4, float = integer + integers, index = 0;
                    for (; index < arity; index++) {
                        const value = index === 0 ? a : index === 1 ? b : index === 2 ? c :
                            index === 3 ? d : index === 4 ? e : f;
                        const kind = kinds[index];
                        if (kind === 5) {
                            const id = webGlDirectObject(this, state, value, type, nullable);
                            if (id < 0) break;
                            packet[integer++] = id;
                        } else if (kind === 3) {
                            if (typeof value !== 'boolean') break;
                            packet[integer++] = value ? 1 : 0;
                        } else {
                            if (typeof value !== 'number') break;
                            if (kind === 4) packet[float++] = webGlDirectFround(value);
                            else {
                                if (kind === 0 ? value >>> 0 !== value :
                                    kind === 1 ? (value | 0) !== value : !webGlWireInteger(value)) break;
                                packet[integer++] = value + 0;
                            }
                        }
                    }
                    if (index === arity) {
                        webGlDirectCommit(this, state, code, integers, arity - integers);
                        if (draws) { state.dirty = true; dirtyWebGlCanvas(this); }
                        return undefined;
                    }
                }
                return webGlDirectApply(general, this, arguments);
            });
    };
    // The most frequent signatures, written out: a loop over kinds costs several times more.
    const webGlDirectStates = (prototypes, names) => {
        for (const prototype of prototypes) for (const name of names.split(' '))
            webGlDirectReplace(prototype, name, (general, code, webgl2) => function(a) {
                const state = webGlContexts.get(this);
                if (arguments.length === 1 && typeof a === 'number' && a >>> 0 === a && webGlDirectRoom(state, webgl2, 1)) {
                    webGlPacket[webGlPacketUsed + 4] = a;
                    webGlDirectCommit(this, state, code, 1, 0);
                    return undefined;
                }
                return webGlDirectApply(general, this, arguments);
            });
    };
    const webGlDirectBindings = (prototypes, name, type) => {
        for (const prototype of prototypes)
            webGlDirectReplace(prototype, name, (general, code, webgl2) => function(target, value) {
                const state = webGlContexts.get(this);
                if (arguments.length === 2 && typeof target === 'number' && target >>> 0 === target &&
                    target !== 0x88ec && webGlDirectRoom(state, webgl2, 2)) {
                    const id = webGlDirectObject(this, state, value, type, true);
                    if (id >= 0) {
                        webGlPacket[webGlPacketUsed + 4] = target;
                        webGlPacket[webGlPacketUsed + 5] = id;
                        webGlDirectCommit(this, state, code, 2, 0);
                        return undefined;
                    }
                }
                return webGlDirectApply(general, this, arguments);
            });
    };
    const webGlDirectParameters = (prototypes, name) => {
        for (const prototype of prototypes)
            webGlDirectReplace(prototype, name, (general, code, webgl2) => function(target, parameter, value) {
                const state = webGlContexts.get(this);
                if (arguments.length === 3 && typeof target === 'number' && typeof parameter === 'number' &&
                    typeof value === 'number' && target >>> 0 === target && parameter >>> 0 === parameter &&
                    (value | 0) === value && webGlDirectRoom(state, webgl2, 3)) {
                    webGlPacket[webGlPacketUsed + 4] = target;
                    webGlPacket[webGlPacketUsed + 5] = parameter;
                    webGlPacket[webGlPacketUsed + 6] = value;
                    webGlDirectCommit(this, state, code, 3, 0);
                    return undefined;
                }
                return webGlDirectApply(general, this, arguments);
            });
    };
    const webGlDirectLists = (prototypes, name, matrix) => {
        const integers = matrix ? 2 : 1, arity = integers + 1;
        for (const prototype of prototypes) webGlDirectReplace(prototype, name,
            (general, code, webgl2) => function(location, a, b) {
                const state = webGlContexts.get(this), list = matrix ? b : a;
                if (arguments.length === arity && webGlWireFloat32(list) && (!matrix || typeof a === 'boolean')) {
                    const count = webGlWireTypedLength(list);
                    if (count > 0 && count <= 62 && webGlDirectRoom(state, webgl2, integers + count)) {
                        const id = webGlDirectObject(this, state, location, 'WebGLUniformLocation', false);
                        let fixed = false;
                        // Shared memory has another getter, and the general method reads it.
                        try { fixed = !webGlDirectResizable(webGlDirectBuffer(list)); } catch (_) { /* Shared. */ }
                        if (id > 0 && fixed) {
                            const packet = webGlPacket;
                            let cursor = webGlPacketUsed + 4;
                            packet[cursor++] = id;
                            if (matrix) packet[cursor++] = a ? 1 : 0;
                            for (let index = 0; index < count; index++) packet[cursor++] = list[index];
                            webGlDirectCommit(this, state, code, integers, count);
                            return undefined;
                        }
                    }
                }
                return webGlDirectApply(general, this, arguments);
            });
    };
    {
        const second = [webGl2Prototype], both = [webGlPrototype, webGl2Prototype];
        webGlDirectStates(both, 'enable disable activeTexture depthFunc blendEquation cullFace frontFace ' +
            'stencilMask enableVertexAttribArray disableVertexAttribArray');
        webGlDirectScalars(both, 'clear', 'u', '', false, true);
        webGlDirectScalars(both, 'blendFunc blendEquationSeparate stencilMaskSeparate', 'uu');
        webGlDirectScalars(both, 'blendFuncSeparate stencilOpSeparate', 'uuuu');
        webGlDirectScalars(both, 'stencilFunc', 'uiu');
        webGlDirectScalars(both, 'viewport scissor', 'iiii');
        webGlDirectParameters(both, 'texParameteri');
        webGlDirectScalars(both, 'depthMask', 'b');
        webGlDirectScalars(both, 'colorMask', 'bbbb');
        webGlDirectScalars(both, 'clearColor blendColor', 'ffff');
        webGlDirectScalars(both, 'depthRange polygonOffset', 'ff');
        webGlDirectScalars(both, 'vertexAttribPointer', 'uiubil');
        webGlDirectScalars(both, 'drawArrays', 'uii', '', false, true);
        webGlDirectScalars(both, 'drawElements', 'uiul', '', false, true);
        webGlDirectScalars(second, 'drawArraysInstanced', 'uiii', '', false, true);
        webGlDirectScalars(second, 'drawElementsInstanced', 'uiuli', '', false, true);
        webGlDirectScalars(second, 'drawRangeElements', 'uuuiul', '', false, true);
        webGlDirectScalars(second, 'vertexAttribDivisor', 'uu');
        webGlDirectScalars(second, 'vertexAttribIPointer', 'uiuil');
        webGlDirectScalars(both, 'useProgram', 'o', 'WebGLProgram', true);
        for (const type of ['Buffer', 'Texture', 'Framebuffer', 'Renderbuffer'])
            webGlDirectBindings(both, 'bind' + type, 'WebGL' + type);
        webGlDirectScalars(second, 'bindVertexArray', 'o', 'WebGLVertexArrayObject', true);
        webGlDirectScalars(both, 'framebufferTexture2D', 'uuuoi', 'WebGLTexture', true);
        webGlDirectScalars(both, 'framebufferRenderbuffer', 'uuuo', 'WebGLRenderbuffer', true);
        webGlDirectScalars(second, 'framebufferTextureLayer', 'uuoii', 'WebGLTexture', true);
        webGlDirectBindings(second, 'bindSampler', 'WebGLSampler');
        webGlDirectScalars(second, 'bindBufferBase', 'uuo', 'WebGLBuffer', true);
        webGlDirectScalars(second, 'bindBufferRange', 'uuoll', 'WebGLBuffer', true);
        for (let count = 1; count <= 4; count++) {
            for (const kind of ['f', 'i']) webGlDirectScalars(both, 'uniform' + count + kind,
                'o' + kind.repeat(count), 'WebGLUniformLocation');
            webGlDirectScalars(second, 'uniform' + count + 'ui', 'o' + 'u'.repeat(count), 'WebGLUniformLocation');
            webGlDirectLists(both, 'uniform' + count + 'fv', false);
            if (count > 1) webGlDirectLists(both, 'uniformMatrix' + count + 'fv', true);
        }
    }
