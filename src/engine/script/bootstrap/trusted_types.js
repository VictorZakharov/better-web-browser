// Trusted Types. Text that becomes markup, script or a script URL must come from a policy that
// the page created, when the Content Security Policy says so. The native side brands the values,
// so script cannot forge them and every same-origin realm recognizes them.
// https://w3c.github.io/trusted-types/dist/spec/
const { trustedText, isTrustedText, timerHandler, markTrustedText, trustedAttributeKind, trustedAttributeText,
    trustedTypesHooks } = (() => {
    const typesHost = (...args) => __hostCall(...args);
    // Filled by the document or worker bindings that follow.
    const hooks = { report() {}, isHandlerAttribute: () => false };
    const constructionToken = {};
    const interfaces = {};
    for (const kind of ['TrustedHTML', 'TrustedScript', 'TrustedScriptURL']) {
        interfaces[kind] = {
            [kind]: class {
                constructor(token, text) {
                    if (token !== constructionToken) throw new TypeError('Illegal constructor');
                    typesHost('trustedValueBrand', this, kind, text);
                }
                toString() { return requiredText(this, kind); }
                toJSON() { return requiredText(this, kind); }
            }
        }[kind];
    }
    /// The text of a value that a policy created as `kind`, or undefined.
    const brandedText = (value, kind) => value !== null && typeof value === 'object'
        ? typesHost('trustedValueText', value, kind) : undefined;
    const isTrustedText = (value, kind) => brandedText(value, kind) !== undefined;
    const requiredText = (value, kind) => {
        const text = brandedText(value, kind);
        if (text === undefined) throw new TypeError('Illegal invocation');
        return text;
    };
    const mark = (kind, text) => new interfaces[kind](constructionToken, text);

    const policies = new WeakMap();
    const policyState = policy => {
        const state = policies.get(policy);
        if (!state) throw new TypeError('Illegal invocation');
        return state;
    };
    const callbackNames = { TrustedHTML: 'createHTML', TrustedScript: 'createScript',
        TrustedScriptURL: 'createScriptURL' };
    const create = (policy, kind, count, input, args) => {
        const { name, callbacks } = policyState(policy);
        if (count === 0) throw new TypeError(`${callbackNames[kind]} requires an input`);
        input = String(input);
        const callback = callbacks[kind];
        if (!callback)
            throw new TypeError(`Policy '${name}' has no ${callbackNames[kind]} function`);
        const text = callback(input, ...args);
        return mark(kind, text == null ? '' : String(text));
    };
    class TrustedTypePolicy {
        constructor(token, name, callbacks) {
            if (token !== constructionToken) throw new TypeError('Illegal constructor');
            policies.set(this, { name, callbacks });
        }
        get name() { return policyState(this).name; }
        createHTML(input, ...args) {
            return create(this, 'TrustedHTML', arguments.length, input, args);
        }
        createScript(input, ...args) {
            return create(this, 'TrustedScript', arguments.length, input, args);
        }
        createScriptURL(input, ...args) {
            return create(this, 'TrustedScriptURL', arguments.length, input, args);
        }
    }

    let defaultPolicy = null;
    const policyNames = new Set();
    const report = (refusals, directive, blockedURI, sample) => {
        for (const originalPolicy of refusals.policies)
            hooks.report({
                documentURI: refusals.documentUrl, sourceFile: refusals.documentUrl, blockedURI,
                effectiveDirective: directive, violatedDirective: directive, originalPolicy,
                sample, disposition: 'enforce'
            });
    };
    const emptyHTML = mark('TrustedHTML', ''), emptyScript = mark('TrustedScript', '');
    const lowerCase = value => String(value).replace(/[A-Z]/g, letter => letter.toLowerCase());
    const htmlNamespace = 'http://www.w3.org/1999/xhtml', svgNamespace = 'http://www.w3.org/2000/svg';
    const xlinkNamespace = 'http://www.w3.org/1999/xlink';
    class TrustedTypePolicyFactory {
        constructor(token) {
            if (token !== constructionToken) throw new TypeError('Illegal constructor');
        }
        createPolicy(name, options = {}) {
            if (arguments.length === 0) throw new TypeError('createPolicy requires a name');
            name = String(name);
            if (options != null && typeof options !== 'object' && typeof options !== 'function')
                throw new TypeError('Policy options must be a dictionary');
            const callbacks = {};
            for (const [kind, member] of Object.entries(callbackNames)) {
                const callback = options?.[member];
                if (callback !== undefined && typeof callback !== 'function')
                    throw new TypeError(`${member} must be a function`);
                callbacks[kind] = callback;
            }
            const refusals = JSON.parse(
                typesHost('trustedTypePolicyRefusals', name, policyNames.has(name)));
            if (refusals.policies.length) {
                report(refusals, 'trusted-types', 'trusted-types-policy', name.slice(0, 40));
                throw new TypeError(`The Content Security Policy forbids the policy '${name}'`);
            }
            if (name === 'default' && defaultPolicy)
                throw new TypeError('The default policy already exists');
            const policy = new TrustedTypePolicy(constructionToken, name, callbacks);
            if (name === 'default') defaultPolicy = policy;
            policyNames.add(name);
            return policy;
        }
        isHTML(value) { return isTrustedText(value, 'TrustedHTML'); }
        isScript(value) { return isTrustedText(value, 'TrustedScript'); }
        isScriptURL(value) { return isTrustedText(value, 'TrustedScriptURL'); }
        get emptyHTML() { return emptyHTML; }
        get emptyScript() { return emptyScript; }
        get defaultPolicy() { return defaultPolicy; }
        getAttributeType(tagName, attribute, elementNs = '', attrNs = '') {
            return trustedAttributeKind(elementNs || htmlNamespace, lowerCase(tagName),
                attrNs || null, lowerCase(attribute));
        }
        getPropertyType(tagName, property, elementNs = '') {
            tagName = lowerCase(tagName);
            property = String(property);
            if (property === 'innerHTML' || property === 'outerHTML') return 'TrustedHTML';
            if ((elementNs || htmlNamespace) !== htmlNamespace) return null;
            if (tagName === 'iframe' && property === 'srcdoc') return 'TrustedHTML';
            if (tagName !== 'script') return null;
            if (property === 'src') return 'TrustedScriptURL';
            return ['innerText', 'text', 'textContent'].includes(property) ? 'TrustedScript' : null;
        }
    }

    // https://w3c.github.io/trusted-types/dist/spec/#process-value-with-a-default-policy-algorithm
    const fromDefaultPolicy = (kind, text, sink) => {
        const callback = defaultPolicy && policies.get(defaultPolicy).callbacks[kind];
        const result = callback ? callback(text, kind, sink) : null;
        return result == null ? null : String(result);
    };
    /// The text that a sink may use for `value`. The value comes back unchanged when it is not a
    /// trusted one and the page does not require one; the sink converts it as it always has.
    /// https://w3c.github.io/trusted-types/dist/spec/#get-trusted-type-compliant-string-algorithm
    const trustedText = (kind, value, sink) => {
        const trusted = brandedText(value, kind);
        if (trusted !== undefined) return trusted;
        if (!typesHost('trustedTypesRequired')) return value;
        if (typeof value === 'symbol') throw new TypeError('Cannot convert a Symbol to a string');
        const text = String(value);
        const replaced = fromDefaultPolicy(kind, text, sink);
        if (replaced !== null) return replaced;
        report(JSON.parse(typesHost('trustedTypeRequirements')), 'require-trusted-types-for',
            'trusted-types-sink', sink + '|' + text.slice(0, 40));
        throw new TypeError(`${sink} requires a ${kind} value in this document`);
    };
    /// A timer's function, or its source for a later `eval`: a trusted value where the page
    /// requires one.
    const timerHandler = (value, sink) => {
        if (typeof value === 'function') return value;
        const text = String(trustedText('TrustedScript', value, sink));
        return typesHost('trustedTypesRequired') ? mark('TrustedScript', text) : text;
    };
    // https://w3c.github.io/trusted-types/dist/spec/#get-trusted-type-data-for-attribute
    const trustedAttributeKind = (elementNs, tagName, attrNs, name) => {
        if (attrNs === null && name.startsWith('on'))
            return hooks.isHandlerAttribute(name.slice(2)) ? 'TrustedScript' : null;
        if (elementNs === htmlNamespace && attrNs === null) {
            if (name === 'src' && tagName === 'script') return 'TrustedScriptURL';
            if (name === 'srcdoc' && tagName === 'iframe') return 'TrustedHTML';
        }
        return elementNs === svgNamespace && tagName === 'script' && name === 'href' &&
            (attrNs === null || attrNs === xlinkNamespace) ? 'TrustedScriptURL' : null;
    };
    const trustedAttributeText = (element, attrNs, name, value) => {
        const kind = name.startsWith('on') || name === 'src' || name === 'srcdoc' || name === 'href'
            ? trustedAttributeKind(element.namespaceURI, element.localName, attrNs, name) : null;
        if (!kind) return String(value);
        const owner = kind === 'TrustedScript' ? 'Element'
            : kind === 'TrustedHTML' ? 'HTMLIFrameElement'
                : element.namespaceURI === svgNamespace ? 'SVGScriptElement' : 'HTMLScriptElement';
        return String(trustedText(kind, value, `${owner} ${name}`));
    };
    // V8 asks this before it compiles a string that `eval` or `Function` was given. The answer is
    // the source to compile, undefined for a value that `eval` returns as it is, or an exception.
    // https://w3c.github.io/trusted-types/dist/spec/#csp-eval
    typesHost('trustedEvalHook', source => {
        const trusted = brandedText(source, 'TrustedScript');
        if (trusted !== undefined) return trusted;
        return typeof source === 'string' ? trustedText('TrustedScript', source, 'eval') : undefined;
    });

    const expose = (name, value) => Object.defineProperty(globalThis, name,
        { value, configurable: true, writable: true });
    for (const Interface of [...Object.values(interfaces), TrustedTypePolicy, TrustedTypePolicyFactory]) {
        Object.defineProperty(Interface.prototype, Symbol.toStringTag,
            { value: Interface.name, configurable: true });
        expose(Interface.name, Interface);
    }
    const factory = new TrustedTypePolicyFactory(constructionToken);
    Object.defineProperty(globalThis, 'trustedTypes',
        { get: () => factory, configurable: true, enumerable: true });
    return { trustedText, isTrustedText, timerHandler, markTrustedText: mark, trustedAttributeKind,
        trustedAttributeText, trustedTypesHooks: hooks };
})();
