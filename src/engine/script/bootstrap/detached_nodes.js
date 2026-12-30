    // `cache` holds every wrapper strongly, so by itself it would keep each node a page has ever
    // seen. When many nodes have piled up, the host names the trees that are no longer in a
    // document. Their wrappers leave the cache and hold one another instead: script that keeps
    // any node of a tree can still walk to the others and find their listeners and properties,
    // and a tree that script has let go of can be collected. docs/detached-node-collection.md
    const DetachedTreeRef = WeakRef;
    const derefDetachedTree = Function.prototype.call.bind(WeakRef.prototype.deref);
    const detachedTrees = new Map(), detachedTreeOf = new WeakMap();

    // Before a tree gains a wrapper or changes shape, the cache takes all of it back. The links
    // above describe the tree as it was when it was released.
    const retainDetachedTree = id => {
        const tree = detachedTrees.has(id) ? derefDetachedTree(detachedTrees.get(id)) : null;
        detachedTrees.delete(id);
        host('retainDetachedTree', id);
        for (const node of tree?.members ?? []) {
            detachedTreeOf.delete(node);
            cache.set(nodeId(node), node);
        }
    };
    const retainDetachedNode = node => {
        const tree = detachedTrees.size ? detachedTreeOf.get(node) : undefined;
        if (tree) retainDetachedTree(tree.id);
    };
    // For `wrap`, about a node that is not in the cache.
    const retainTreeOfNodeId = id => {
        const tree = detachedTrees.size ? host('detachedTreeOf', id) : 0;
        if (tree) retainDetachedTree(tree);
    };

    // "tree,node,node;tree,node" to release, and "tree,tree" that no longer exist.
    globalThis.__releaseDetachedTrees = (released, gone) => {
        for (const id of gone ? gone.split(',') : []) detachedTrees.delete(Number(id));
        for (const record of released ? released.split(';') : []) {
            const [id, ...nodes] = record.split(',').map(Number);
            const members = nodes.map(node => cache.get(node) ?? host('nodeWrapper', node)).filter(Boolean);
            const tree = { id, members };
            for (const node of members) detachedTreeOf.set(node, tree);
            for (const node of nodes) cache.delete(node);
            detachedTrees.set(id, new DetachedTreeRef(tree));
        }
    };

