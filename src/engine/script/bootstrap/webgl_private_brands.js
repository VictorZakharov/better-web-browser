    // Web IDL receiver checks use implementation slots, never author-overridable
    // WeakMap methods or constructors. The slot is a private field that a constructor
    // returning its argument installs on an existing object: reading it is a property
    // load, several times cheaper than a WeakMap lookup, and costs the collector nothing.
    const webGlCarrier = function(value) { return value; };
    const webGlPrivateBrands = () => class extends webGlCarrier {
        #record;
        constructor(key, record) { super(key); this.#record = record; }
        static has(key) { return this.get(key) !== undefined; }
        static get(key) {
            return key !== null && (typeof key === 'object' || typeof key === 'function') && #record in key
                ? key.#record : undefined;
        }
        static set(key, record) {
            if (#record in key) key.#record = record;
            else new this(key, record);
        }
        static delete(key) {
            const had = this.has(key);
            if (had) key.#record = undefined;
            return had;
        }
    };
