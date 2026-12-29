    // Runs after every interface is defined and before author code can add its own classes.
    (() => {
        const prototypes = globalThis.__cloneInterfacePrototypes;
        delete globalThis.__cloneInterfacePrototypes;
        for (const holder of [globalThis, globalThis.Intl, globalThis.WebAssembly]) {
            if (!holder) continue;
            for (const name of Object.getOwnPropertyNames(holder)) {
                const { value } = Object.getOwnPropertyDescriptor(holder, name);
                const prototype = typeof value === 'function' && value.prototype;
                if (prototype && prototype !== Object.prototype) prototypes.add(prototype);
            }
        }
        // Generators and iterators have no global constructor.
        prototypes.add(Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())));
    })();
