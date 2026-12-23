    // The control realm publishes only what an author changed since the last
    // publication. A game holds hundreds of voices and edits a few of them every
    // frame; re-serializing all of them took longer than drawing the frame.
    // Clips recently played stay in the rendering realm for the next shot.
    const MAX_WARM_AUDIO_ASSET_BYTES = 64 * 1024 * 1024;
    let audioRenderSent = null;
    const resetAudioRenderChanges = () => {
        audioRenderSent = { nodes: new Map(), edits: -1, revision: -1, listener: -1,
            assets: '', warm: new Map(), reset: true };
        audioRenderKnownAssets = new Set();
        audioRenderUsedAssets = new Set();
    };
    const audioRenderParameterNames = new WeakMap();
    const audioRenderParameterName = (owner, parameter) => {
        let name = audioRenderParameterNames.get(parameter);
        if (name === undefined) {
            name = Object.entries(audioRenderDescriptors(owner))
                .find(([, property]) => property.value === parameter)?.[0] ?? null;
            audioRenderParameterNames.set(parameter, name);
        }
        return name;
    };
    const audioRenderEdges = (context, state, node) => {
        const edges = [];
        for (const port of audioNodeState.get(node).outputs) for (const edge of port) {
            const parameter = audioParamState.get(edge.destination);
            const owner = parameter?.owner ?? edge.destination;
            if (!state.nodes.has(owner) && owner !== context.listener) continue;
            edges.push([audioRenderId(owner),
                parameter ? audioRenderParameterName(owner, edge.destination) : null,
                edge.output, edge.input]);
        }
        return edges;
    };
    const audioRenderNodeAssets = extra => [extra.acquired, extra.wave, extra.samples,
        extra.bank, ...(extra.packets ?? [])].filter(id => typeof id === 'number');
    // Returns null when nothing changed. `commit` records the publication, so a
    // refused transfer is offered again in full by the next task.
    const audioRenderChanges = context => {
        const sent = audioRenderSent;
        const state = audioContextState.get(context);
        if (sent.edits === state.edits && sent.revision === state.graphRevision &&
            !state.captureSources) return null;
        const routed = sent.revision !== state.graphRevision;
        const nodes = [], edges = [], removed = [], commits = [];
        audioRenderUsedAssets = new Set(audioRenderKnownAssets);
        const used = new Map();
        for (const node of state.nodes) {
            const { edits } = audioNodeState.get(node);
            const previous = sent.nodes.get(node);
            // Capture tracks are muted and filled outside the graph's own setters.
            const capture = !!state.captureSources && node instanceof MediaStreamAudioSourceNode;
            const edited = previous?.edits !== edits || capture;
            const next = !edited ? previous :
                previous ? { ...previous, edits } : { edits, edges: '[]' };
            if (edited) {
                const control = audioRenderNode(node);
                const serialized = capture ? audioRenderStringify(control) : null;
                if (!capture || serialized !== previous?.serialized) nodes.push(control);
                next.id = control.id;
                next.serialized = serialized;
                next.assets = [...audioRenderNodeAssets(control.extra),
                    ...Object.values(control.parameters).flatMap(parameter => parameter.events)
                        .map(event => event.values).filter(id => typeof id === 'number')];
            }
            for (const id of next.assets) used.set(id, true);
            if (routed) {
                const list = audioRenderEdges(context, state, node);
                const serialized = audioRenderStringify(list);
                if (serialized !== next.edges) {
                    edges.push([next.id, list]);
                    commits.push([node, { ...next, edges: serialized }]);
                    continue;
                }
            }
            if (edited) commits.push([node, next]);
        }
        if (routed) for (const [node, entry] of sent.nodes)
            if (!state.nodes.has(node)) removed.push(entry.id);
        let listener = null;
        if (sent.listener !== state.listenerEdits) {
            listener = { id: audioRenderId(context.listener),
                parameters: audioRenderParameters(context.listener) };
            sent.listenerAssets = Object.values(listener.parameters)
                .flatMap(parameter => parameter.events)
                .map(event => event.values).filter(id => typeof id === 'number');
        }
        for (const id of sent.listenerAssets) used.set(id, true);
        // Most recently used last; the oldest idle clips give way first.
        const warm = new Map(sent.warm);
        for (const id of used.keys()) {
            warm.delete(id);
            warm.set(id, audioRenderAssetBytes.get(id) ?? 0);
        }
        let bytes = 0;
        for (const size of warm.values()) bytes += size;
        for (const [id, size] of warm) {
            if (bytes <= MAX_WARM_AUDIO_ASSET_BYTES) break;
            if (used.has(id)) continue;
            warm.delete(id);
            bytes -= size;
        }
        const assets = [...warm.keys()].sort((a, b) => a - b);
        const assetList = assets.join();
        const changes = { reset: sent.reset, nodes, removed, edges, listener,
            assets: assetList === sent.assets ? null : assets };
        const commit = () => {
            for (const [node, entry] of commits) sent.nodes.set(node, entry);
            for (const node of sent.nodes.keys())
                if (!state.nodes.has(node)) sent.nodes.delete(node);
            Object.assign(sent, { edits: state.edits, revision: state.graphRevision,
                listener: state.listenerEdits, assets: assetList, warm, reset: false });
            audioRenderKnownAssets = new Set(assets);
            for (const id of audioRenderAssetBytes.keys())
                if (!warm.has(id)) audioRenderAssetBytes.delete(id);
        };
        const empty = !changes.reset && !nodes.length && !removed.length && !edges.length &&
            !listener && !changes.assets;
        return { serialized: empty ? '' : audioRenderStringify(changes), commit };
    };
