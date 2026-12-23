    // Pages that draw their own interface read the same attributes on every frame. A native count
    // of document changes, which script reads from memory, tells whether an earlier answer stands.
    const domChanges = new Uint32Array(host('domChangeCount'));
    const attributeTexts = new WeakMap();
    /// The value of the attribute with the qualified name `name`, or null.
    const attributeText = (element, name) => {
        const changes = domChanges[0];
        let known = attributeTexts.get(element);
        if (known === undefined) {
            known = {changes, texts:null};
            attributeTexts.set(element, known);
        } else if (known.changes === changes) {
            const text = known.texts?.get(name);
            if (text !== undefined) return text;
        } else {
            known.changes = changes;
            known.texts?.clear();
        }
        const text = host('attrGet', nodeId(element), name);
        // Long texts, such as embedded images, are not worth a second copy.
        if (text === null || text.length <= 1024) (known.texts ??= new Map()).set(name, text);
        return text;
    };
