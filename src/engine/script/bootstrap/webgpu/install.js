    // https://gpuweb.github.io/gpuweb/#gpu-interface
    for (const name in gpuNamespaces) {
        const constants = gpuNamespaces[name], namespace = {};
        for (const key in constants) gpuDefine(namespace, key, {value:constants[key], enumerable:true});
        gpuDefine(namespace, Symbol.toStringTag, {value:name, configurable:true});
        gpuInterfaces[name] = namespace;
    }
    for (const name in gpuInterfaces)
        gpuDefine(globalThis, name, {value:gpuInterfaces[name], writable:true, configurable:true});
    const gpuRoot = gpuWrap('GPU', {wgslLanguageFeatures:gpuLanguageFeatures(gpuWgslFeatures)});
    gpuDefine(webGpuNavigator, 'gpu', {enumerable:true, configurable:true, get() { return gpuRoot; }});
