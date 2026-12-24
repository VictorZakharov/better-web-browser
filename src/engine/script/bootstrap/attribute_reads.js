    // Pages that draw their own interface read the same attributes and walk the same nodes on
    // every frame. Native code counts the changes to each node, its attributes, text, child list
    // and parent. Script reads that count from memory and keeps earlier answers until it moves.
    const nodeChanges = new Uint32Array(host('nodeChangeCounts'));
    const nodeReads = new WeakMap();
    class NodeReads {
        constructor(slot) {
            this.slot = slot;
            this.siblingsOf = null;
            this.siblingChanges = 0;
            this.next = null;
            this.previous = null;
            this.forget();
        }
        forget() {
            this.changes = nodeChanges[this.slot];
            this.texts = null;
            this.parent = undefined;
            this.firstChild = undefined;
            this.lastChild = undefined;
        }
    }
    /// What script read from `node` since its last change.
    const readsOf = node => {
        let reads = nodeReads.get(node);
        if (reads === undefined) {
            const id = nodeId(node);
            reads = new NodeReads(host('nodeSlot', id));
            if (id) nodeReads.set(node, reads);
        } else if (reads.changes !== nodeChanges[reads.slot]) reads.forget();
        return reads;
    };
    /// Moves with every change to `node` itself.
    const changesOf = node => readsOf(node).changes;
    /// The value of the attribute with the qualified name `name`, or null.
    const attributeText = (element, name) => {
        const reads = readsOf(element);
        const known = reads.texts?.get(name);
        if (known !== undefined) return known;
        const text = host('attrGet', nodeId(element), name);
        // Long texts, such as embedded images, are not worth a second copy.
        if (text === null || text.length <= 1024) (reads.texts ??= new Map()).set(name, text);
        return text;
    };
    /// The node that `link`, a parent or child link, leads to from `node`, or null.
    const linkedNode = (node, link) => {
        const reads = readsOf(node);
        if (reads[link] !== undefined) return reads[link];
        const linked = wrap(host(link, nodeId(node)));
        // Wrapping can run a custom element's constructor, which may change the tree.
        if (reads.changes === nodeChanges[reads.slot]) reads[link] = linked;
        return linked;
    };
    /// The sibling after or before `node`, or null. It stands until the child list changes.
    const siblingNode = (node, next) => {
        const parent = linkedNode(node, 'parent');
        if (parent === null) return null;
        const reads = readsOf(node);
        const list = readsOf(parent);
        if (reads.siblingsOf !== list || reads.siblingChanges !== list.changes) {
            reads.siblingsOf = list;
            reads.siblingChanges = list.changes;
            reads.next = reads.previous = undefined;
        }
        const known = next ? reads.next : reads.previous;
        if (known !== undefined) return known;
        const sibling = wrap(host(next ? 'nextSibling' : 'previousSibling', nodeId(node)));
        if (reads.siblingChanges === nodeChanges[list.slot]) {
            if (next) reads.next = sibling;
            else reads.previous = sibling;
        }
        return sibling;
    };
