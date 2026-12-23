    // Web IDL conversion failures propagate without IteratorClose, unlike
    // Array.from/spread. https://webidl.spec.whatwg.org/#create-sequence-from-iterable
    const idlSequenceApply = Reflect.apply;
    const idlSequenceDefine = Object.defineProperty;
    const idlSequenceObject = value => value !== null &&
        (typeof value === 'object' || typeof value === 'function');
    const idlSequenceFromIterator = (value, method, convert) => {
        const iterator = idlSequenceApply(method, value, []);
        if (!idlSequenceObject(iterator)) throw new TypeError('Invalid sequence iterator');
        const next = iterator.next, result = [];
        for (;;) {
            const step = idlSequenceApply(next, iterator, []);
            if (!idlSequenceObject(step)) throw new TypeError('Invalid sequence iterator result');
            if (step.done) return result;
            idlSequenceDefine(result, result.length, {value:convert(step.value),
                enumerable:true, configurable:true, writable:true});
        }
    };
    const idlSequenceIsArray = Array.isArray, idlSequenceValues = Array.prototype[Symbol.iterator];
    const idlSequenceIterator = Object.getPrototypeOf([][Symbol.iterator]());
    const idlSequenceNext = idlSequenceIterator.next;
    // Arrays that iterate as the language defines give the same values by index.
    const idlSequenceFromArray = (value, convert) => {
        // Storing over an element of its own never reaches a setter that the author put
        // on Array.prototype. Most sequences are short.
        const result = [0, 0, 0, 0, 0, 0, 0, 0];
        let index = 0;
        for (; index < value.length; index++) {
            const item = convert(value[index]);
            if (index < result.length) result[index] = item;
            else idlSequenceDefine(result, index, {value:item, enumerable:true, configurable:true, writable:true});
        }
        if (result.length !== index) result.length = index;
        return result;
    };
    const idlSequence = (value, convert) => {
        if (!idlSequenceObject(value)) throw new TypeError('Expected an iterable object');
        const method = value[Symbol.iterator];
        if (method === idlSequenceValues && idlSequenceIterator.next === idlSequenceNext && idlSequenceIsArray(value))
            return idlSequenceFromArray(value, convert);
        if (typeof method !== 'function') throw new TypeError('Sequence is not iterable');
        return idlSequenceFromIterator(value, method, convert);
    };
