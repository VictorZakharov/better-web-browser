    // Web IDL conversions for WebGPU arguments. They run before any native
    // message exists, so a throwing author getter leaves no partial operation.
    // https://webidl.spec.whatwg.org/#js-type-mapping
    const gpuApply = Reflect.apply, gpuCreate = Object.create, gpuDefine = Object.defineProperty;
    const gpuOwnKeys = Reflect.ownKeys, gpuOwnProperty = Object.getOwnPropertyDescriptor;
    const gpuTrunc = Math.trunc, gpuFround = Math.fround, gpuFinite = Number.isFinite;
    const gpuWellFormed = Function.prototype.call.bind(String.prototype.toWellFormed);
    const gpuQuote = JSON.stringify, gpuParse = JSON.parse;
    const gpuIsArray = Array.isArray;
    const GpuMap = Map, GpuPromise = Promise, GpuTypeError = TypeError, GpuDOMException = DOMException;
    const gpuMapGet = Function.prototype.call.bind(Map.prototype.get);
    const gpuMapSet = Function.prototype.call.bind(Map.prototype.set);
    const gpuMapHas = Function.prototype.call.bind(Map.prototype.has);
    const gpuMapSize = Function.prototype.call.bind(gpuOwnProperty(Map.prototype, 'size').get);
    const gpuMapDelete = Function.prototype.call.bind(Map.prototype.delete);
    const gpuReject = error => gpuApply(GpuPromise.reject, GpuPromise, [error]);
    const gpuPush = (list, value) => {
        // An author setter on Array.prototype must never observe private lists.
        gpuDefine(list, list.length, {value, writable:true, enumerable:true, configurable:true});
    };
    // JSON.stringify would call an author's toJSON on arrays and objects, which
    // some libraries still define. Messages hold only converted values.
    const gpuStringify = value => {
        if (typeof value === 'string') return gpuQuote(value);
        if (value === null || typeof value !== 'object') return `${value}`;
        let text = '';
        if (gpuIsArray(value)) {
            for (let index = 0; index < value.length; index++)
                text += (index ? ',' : '') + gpuStringify(value[index]);
            return `[${text}]`;
        }
        const keys = gpuOwnKeys(value);
        for (let index = 0; index < keys.length; index++) {
            const member = value[keys[index]];
            if (member !== undefined)
                text += `${text && ','}${gpuQuote(keys[index])}:${gpuStringify(member)}`;
        }
        return `{${text}}`;
    };
    const gpuObject = value => value !== null && (typeof value === 'object' || typeof value === 'function');
    const gpuFail = message => { throw new GpuTypeError(message); };

    const gpuInteger = (minimum, maximum, name) => (value, path) => {
        value = +value;
        if (!gpuFinite(value)) gpuFail(`${path} is not a finite ${name}`);
        value = gpuTrunc(value);
        if (value < minimum || value > maximum) gpuFail(`${path} is outside the ${name} range`);
        return value === 0 ? 0 : value;
    };
    const gpuU32 = gpuInteger(0, 4294967295, 'unsigned long');
    const gpuU64 = gpuInteger(0, 9007199254740991, 'unsigned long long');
    const gpuI32 = gpuInteger(-2147483648, 2147483647, 'long');
    const gpuClampU16 = value => {
        value = +value;
        if (!(value > 0)) return 0;
        if (value >= 65535) return 65535;
        // [Clamp] rounds to nearest, choosing the even integer on ties.
        const floor = gpuTrunc(value), fraction = value - floor;
        return fraction > 0.5 || fraction === 0.5 && floor % 2 === 1 ? floor + 1 : floor;
    };
    const gpuF64 = (value, path) => {
        value = +value;
        return gpuFinite(value) ? value : gpuFail(`${path} is not a finite double`);
    };
    const gpuF32 = (value, path) => {
        value = gpuFround(+value);
        return gpuFinite(value) ? value : gpuFail(`${path} is not a finite float`);
    };
    const gpuBoolean = value => !!value;
    const gpuString = value => `${value}`;
    const gpuUsv = value => gpuWellFormed(`${value}`);
    const gpuNullable = convert => (value, path) => value === null || value === undefined ? null : convert(value, path);
    const gpuEnum = (name, values) => {
        const allowed = gpuCreate(null);
        for (const value of values) allowed[value] = true;
        return (value, path) => {
            value = `${value}`;
            return allowed[value] === true ? value : gpuFail(`${path}: "${value}" is not a valid ${name}`);
        };
    };
    const gpuSequence = convert => (value, path) => idlSequence(value, item => convert(item, path));
    const gpuRecordOf = (key, convert) => (value, path) => {
        if (!gpuObject(value)) gpuFail(`${path} is not an object`);
        const result = [];
        const keys = gpuOwnKeys(value);
        for (let index = 0; index < keys.length; index++) {
            const descriptor = gpuOwnProperty(value, keys[index]);
            if (!descriptor?.enumerable) continue;
            if (typeof keys[index] === 'symbol') gpuFail(`${path} has a symbol key`);
            gpuPush(result, [key(keys[index]), convert(value[keys[index]], path)]);
        }
        return result;
    };

    // Dictionary members are read in lexicographical order, base members first.
    // `gpuRequired` marks a required member; `undefined` means no default.
    const gpuRequired = Symbol('required');
    const gpuDictionary = (name, members, base = null) => {
        const own = members.sort((left, right) => left[0] < right[0] ? -1 : 1);
        const all = base ? [...base.members, ...own] : own;
        const convert = value => {
            if (value !== undefined && value !== null && !gpuObject(value)) gpuFail(`${name} is not an object`);
            const result = gpuCreate(null);
            for (let index = 0; index < all.length; index++) {
                const member = all[index], key = member[0];
                const given = value === undefined || value === null ? undefined : value[key];
                if (given !== undefined) result[key] = member[1](given, `${name}.${key}`);
                else if (member[2] === gpuRequired) gpuFail(`${name}.${key} is required`);
                else if (member[2] !== undefined)
                    result[key] = typeof member[2] === 'function' ? member[2]() : member[2];
            }
            return result;
        };
        convert.members = all;
        return convert;
    };
    const gpuLabelled = gpuDictionary('GPUObjectDescriptorBase', [['label', gpuUsv, '']]);

    // (sequence<T> or Dictionary) unions, normalized to fixed-length arrays.
    const gpuTuple = (name, item, minimum, maximum, fallback, dictionary) => (value, path) => {
        if (gpuObject(value)) {
            const method = value[Symbol.iterator];
            if (method !== undefined && method !== null) {
                const list = idlSequenceFromIterator(value, method, entry => item(entry, path));
                if (list.length < minimum || list.length > maximum)
                    gpuFail(`${path}: ${name} needs ${minimum} to ${maximum} numbers`);
                while (list.length < maximum) gpuPush(list, fallback);
                return list;
            }
        }
        return dictionary(value);
    };
    const gpuColorDictionary = gpuDictionary('GPUColorDict',
        [['r', gpuF64, gpuRequired], ['g', gpuF64, gpuRequired], ['b', gpuF64, gpuRequired], ['a', gpuF64, gpuRequired]]);
    const gpuColor = gpuTuple('GPUColor', gpuF64, 4, 4, 0, value => {
        const color = gpuColorDictionary(value);
        return [color.r, color.g, color.b, color.a];
    });
    const gpuOriginDictionary = gpuDictionary('GPUOrigin3DDict',
        [['x', gpuU32, 0], ['y', gpuU32, 0], ['z', gpuU32, 0]]);
    const gpuOrigin3 = gpuTuple('GPUOrigin3D', gpuU32, 0, 3, 0, value => {
        const origin = gpuOriginDictionary(value);
        return [origin.x, origin.y, origin.z];
    });
    const gpuOrigin2Dictionary = gpuDictionary('GPUOrigin2DDict', [['x', gpuU32, 0], ['y', gpuU32, 0]]);
    const gpuOrigin2 = gpuTuple('GPUOrigin2D', gpuU32, 0, 2, 0, value => {
        const origin = gpuOrigin2Dictionary(value);
        return [origin.x, origin.y];
    });
    const gpuExtentDictionary = gpuDictionary('GPUExtent3DDict',
        [['width', gpuU32, gpuRequired], ['height', gpuU32, 1], ['depthOrArrayLayers', gpuU32, 1]]);
    const gpuExtent = gpuTuple('GPUExtent3D', gpuU32, 1, 3, 1, value => {
        const extent = gpuExtentDictionary(value);
        return [extent.width, extent.height, extent.depthOrArrayLayers];
    });
