    // DOM exposes one live NamedNodeMap per element and stable Attr wrappers. The Proxy
    // preserves Web IDL's indexed-before-prototype-before-named property lookup order.
    const attributeConstructionToken = {};
    const attributeCollections = new WeakMap();
    const htmlAttributeNameModes = new WeakMap();
    const namedNodeMapElements = new WeakMap();
    const xmlNamespace = 'http://www.w3.org/XML/1998/namespace';
    const xmlnsNamespace = 'http://www.w3.org/2000/xmlns/';

    const normalizedNamespace = namespace => {
        namespace = namespace == null ? null : String(namespace);
        return namespace === '' ? null : namespace;
    };
    const validAttributeLocalName = name => name.length > 0 && !/[\0\t\n\f\r \/=>]/u.test(name);
    const validateAttributeLocalName = name => {
        if (!validAttributeLocalName(name))
            throw new DOMException('The attribute name is invalid', 'InvalidCharacterError');
        return name;
    };
    const validateAndExtractAttributeName = (namespace, qualifiedName) => {
        namespace = normalizedNamespace(namespace);
        qualifiedName = String(qualifiedName);
        let prefix = null;
        let localName = qualifiedName;
        const separator = qualifiedName.indexOf(':');
        if (separator >= 0) {
            prefix = qualifiedName.slice(0, separator);
            localName = qualifiedName.slice(separator + 1);
            if (!prefix || /[\0\t\n\f\r \/>]/u.test(prefix))
                throw new DOMException('The namespace prefix is invalid', 'InvalidCharacterError');
        }
        validateAttributeLocalName(localName);
        if (prefix !== null && namespace === null)
            throw new DOMException('A prefix requires a namespace', 'NamespaceError');
        if (prefix === 'xml' && namespace !== xmlNamespace)
            throw new DOMException('The xml prefix requires the XML namespace', 'NamespaceError');
        if ((qualifiedName === 'xmlns' || prefix === 'xmlns') && namespace !== xmlnsNamespace)
            throw new DOMException('The xmlns name requires the XMLNS namespace', 'NamespaceError');
        if (namespace === xmlnsNamespace && qualifiedName !== 'xmlns' && prefix !== 'xmlns')
            throw new DOMException('The XMLNS namespace requires an xmlns name', 'NamespaceError');
        return { namespace, prefix, localName, qualifiedName };
    };
    const qualifiedAttributeName = (prefix, localName) => prefix === null ? localName : prefix + ':' + localName;
    const attributeKey = (namespace, localName) => (namespace || '') + '\u001f' + localName;
    const usesHtmlAttributeNames = element => {
        let mode = htmlAttributeNameModes.get(element);
        if (mode === undefined) {
            mode = element.namespaceURI === htmlNamespace && host('isHtmlDocument', nodeId(element));
            htmlAttributeNameModes.set(element, mode);
        }
        return mode;
    };
    resetAttributeNameMode = root => {
        const pending = [root];
        while (pending.length) {
            const node = pending.pop();
            if (node instanceof Element) htmlAttributeNameModes.delete(node);
            pending.push(...node.childNodes);
            const shadowRoot = shadowRootForTraversal(node);
            if (shadowRoot) pending.push(shadowRoot);
        }
    };
    const normalizedQualifiedName = (element, name) => {
        name = String(name);
        return usesHtmlAttributeNames(element) ? name.toLowerCase() : name;
    };
    const attributeRecords = element => host('attrRecords', nodeId(element));
    const cacheForAttributes = element => {
        let state = attributeCollections.get(element);
        if (!state) {
            state = { attributes: new Map(), collection: null, snapshot: null, version: -1, changes: -1 };
            attributeCollections.set(element, state);
        }
        return state;
    };


    const createDetachedAttribute = (ownerDocument, namespace, prefix, localName, value = '') =>
        new Attr(attributeConstructionToken, ownerDocument, {
            namespace, prefix, localName, qualifiedName: qualifiedAttributeName(prefix, localName), value
        });
    const attrForRecord = (element, record) => {
        const state = cacheForAttributes(element);
        const key = attributeKey(record.namespace, record.localName);
        let attribute = state.attributes.get(key);
        if (!attribute || attribute.ownerElement !== element) {
            attribute = new Attr(attributeConstructionToken, element.ownerDocument, record, element);
            state.attributes.set(key, attribute);
        } else {
            synchronizeAttribute(attribute, record);
        }
        return attribute;
    };
    const snapshotAttributes = element => {
        const state = cacheForAttributes(element);
        // Iterating `attributes` asks for the length and one item per step.
        const changes = changesOf(element);
        if (state.snapshot !== null && state.changes === changes) return state.snapshot;
        state.changes = changes;
        const version = host('nodeVersion', nodeId(element));
        if (state.snapshot !== null && state.version === version) return state.snapshot;
        const seen = new Set();
        const attributes = attributeRecords(element).map(record => {
            seen.add(attributeKey(record.namespace, record.localName));
            return attrForRecord(element, record);
        });
        for (const [key, attribute] of state.attributes) {
            if (!seen.has(key) && attribute.ownerElement === element) {
                detachAttributeState(attribute);
                state.attributes.delete(key);
            }
        }
        state.snapshot = attributes;
        state.version = version;
        return attributes;
    };
    const recordByQualifiedName = (element, qualifiedName) => {
        qualifiedName = normalizedQualifiedName(element, qualifiedName);
        return attributeRecords(element).find(record => record.qualifiedName === qualifiedName) || null;
    };
    const recordByNamespace = (element, namespace, localName) => {
        namespace = normalizedNamespace(namespace);
        localName = String(localName);
        return attributeRecords(element).find(record =>
            record.namespace === namespace && record.localName === localName) || null;
    };
    const maybeRefreshNamedProperties = (element, namespace, localName, oldValue, newValue) => {
        if (namespace !== null || (localName !== 'id' && localName !== 'name')) return;
        // Only names on the document tree participate in Window named access.
        // Newly added names are known to exist, while the old name must still
        // be checked for another matching element after a rename or removal.
        if (host('rootNode', nodeId(element), false) !== nodeId(document)) return;
        if (nativeNodeNamespace(element) !== htmlNamespace ||
            (localName === 'name' && !['embed', 'form', 'iframe', 'img', 'object']
                .includes(nativeNodeLocalName(element)))) return;
        if (oldValue && oldValue !== newValue) refreshWindowNamedPropertyValues([oldValue]);
        if (newValue) refreshWindowNamedPropertyValues([newValue], true);
    };
    const queueAttributeMutation = (element, record, oldValue, newValue) => {
        // Versions count per tree, so moving the element could make an old one current again.
        const cached = attributeCollections.get(element);
        if (cached) cached.snapshot = null;
        canvasAttributeChanged(element, record.namespace, record.localName);
        popoverAttributeChanged(element, record.namespace, record.localName, oldValue, newValue);
        popoverTargetAttributeChanged(element, record.namespace, record.localName);
        if (record.namespace === null && record.localName === 'type'
            && element.localName === 'input'
            && String(oldValue || '').toLowerCase() !== String(newValue || '').toLowerCase()) {
            invalidateInputFileSelection(element);
            textInputTypeChanged(element, oldValue, newValue);
        }
        if (record.namespace === null && record.localName === 'value'
            && element.localName === 'input') reconcileTextSelectionValue(element);
        eventHandlerAttributeChanged(element, record, newValue);
        queueMutationRecord(element, 'attributes', {
            attributeName: record.localName,
            attributeNamespace: record.namespace,
            oldValue
        });
        customElementAttributeChanged(element, record.localName, oldValue, newValue, record.namespace);
        if (record.namespace === null && record.localName === 'src' && newValue !== null
            && element instanceof HTMLMediaElement) mediaSourceAttributeChanged(element);
        if (record.namespace === null && (record.localName === 'data' || record.localName === 'type')
            && element.localName === 'object') objectResourceAttributeChanged(element);
    };
    // DOM's "set an attribute value" is an internal algorithm. CSSOM uses it
    // to update inline style without invoking an author-overridden setAttribute.
    const setAttributeValueInternal = (element, name, value) => {
        const existing = (name === 'width' || name === 'height') &&
            nativeNodeLocalName(element) === 'canvas' ? recordByQualifiedName(element, name) : null;
        validateCanvasAttributeSet(element, existing?.namespace ?? null, existing?.localName ?? name);
        const transitionBefore = transitionBeforeAttributeChange(element, name, value);
        const record = host('attrSet', nodeId(element), name, value);
        transitionAfterAttributeChange(element, transitionBefore);
        const oldValue = record?.value ?? null;
        const current = record ? { ...record, value } : {
            namespace: null, prefix: null, localName: name, qualifiedName: name, value
        };
        if (element.localName === 'img' &&
            (current.localName === 'src' || current.localName === 'srcset')) {
            resetImageElementState(element);
        }
        maybeRefreshNamedProperties(element, current.namespace, current.localName, oldValue, value);
        // Named access is live before CE reactions: a callback may immediately
        // mutate the attribute again, and its nested refresh must win.
        queueAttributeMutation(element, current, oldValue, value);
        maybeRefreshPatternVerdict(element, current.localName);
    };
    const detachAttribute = (element, record, attribute) => {
        cacheForAttributes(element).attributes.delete(attributeKey(record.namespace, record.localName));
        detachAttributeState(attribute, record.value);
    };
    const detachCachedAttribute = (element, record) => {
        const state = attributeCollections.get(element);
        if (!state) return;
        const key = attributeKey(record.namespace, record.localName);
        const attribute = state.attributes.get(key);
        if (!attribute || attribute.ownerElement !== element) return;
        state.attributes.delete(key);
        detachAttributeState(attribute, record.value);
    };
    const setAttachedAttributeValue = (attribute, value) => {
        const element = attribute.ownerElement;
        validateCanvasAttributeSet(element, attribute.namespaceURI, attribute.localName);
        const oldValue = attribute.value;
        const transitionBefore = attribute.namespaceURI === null ?
            transitionBeforeAttributeChange(element, attribute.localName, value) : null;
        host('attrSetNs', nodeId(element), attribute.namespaceURI || '', attribute.prefix || '', attribute.localName, value);
        transitionAfterAttributeChange(element, transitionBefore);
        attributeStates.get(attribute).value = value;
        maybeRefreshNamedProperties(element, attribute.namespaceURI, attribute.localName,
            oldValue, attribute.value);
        queueAttributeMutation(element, {
            namespace: attribute.namespaceURI, localName: attribute.localName
        }, oldValue, value);
    };

    class NamedNodeMap {
        constructor(token, element) {
            if (token !== attributeConstructionToken) throw new TypeError('Illegal constructor');
            namedNodeMapElements.set(this, element);
        }
        get length() { return snapshotAttributes(namedNodeMapElements.get(this)).length; }
        item(index) { return snapshotAttributes(namedNodeMapElements.get(this))[Number(index) >>> 0] || null; }
        getNamedItem(qualifiedName) {
            const element = namedNodeMapElements.get(this);
            const record = recordByQualifiedName(element, qualifiedName);
            return record ? attrForRecord(element, record) : null;
        }
        getNamedItemNS(namespace, localName) {
            const element = namedNodeMapElements.get(this);
            const record = recordByNamespace(element, namespace, localName);
            return record ? attrForRecord(element, record) : null;
        }
        setNamedItem(attribute) { return setAttributeNodeFor(namedNodeMapElements.get(this), attribute); }
        setNamedItemNS(attribute) { return setAttributeNodeFor(namedNodeMapElements.get(this), attribute); }
        removeNamedItem(qualifiedName) {
            const attribute = this.getNamedItem(qualifiedName);
            if (!attribute) throw new DOMException('The attribute was not found', 'NotFoundError');
            return removeAttributeNodeFor(namedNodeMapElements.get(this), attribute);
        }
        removeNamedItemNS(namespace, localName) {
            const attribute = this.getNamedItemNS(namespace, localName);
            if (!attribute) throw new DOMException('The attribute was not found', 'NotFoundError');
            return removeAttributeNodeFor(namedNodeMapElements.get(this), attribute);
        }
    }
    Object.defineProperty(NamedNodeMap.prototype, Symbol.toStringTag, { value: 'NamedNodeMap', configurable: true });
    installIndexedIterator(NamedNodeMap.prototype);

    const arrayIndex = property => {
        if (typeof property !== 'string') return null;
        const first = property.charCodeAt(0) - 48;
        if (!(first >= 0 && first <= 9)) return null;
        if (property.length === 1) return first;
        const index = Number(property);
        return Number.isInteger(index) && index >= 0 && index < 0xffffffff && String(index) === property
            ? index : null;
    };
    const supportedAttributeNames = element => {
        const htmlNames = usesHtmlAttributeNames(element);
        return [...new Set(attributeRecords(element).map(record => record.qualifiedName))]
            .filter(name => !htmlNames || name === name.toLowerCase());
    };
    const namedPropertyAttribute = (target, property) => {
        const element = namedNodeMapElements.get(target);
        return supportedAttributeNames(element).includes(property) ? target.getNamedItem(property) : null;
    };
    const namedNodeMapProxy = collection => {
        const proxy = new Proxy(collection, {
        get(target, property, receiver) {
            const index = arrayIndex(property);
            if (index !== null) return target.item(index) || undefined;
            if (Reflect.has(target, property)) return Reflect.get(target, property, receiver);
            return typeof property === 'string' ? namedPropertyAttribute(target, property) || undefined : undefined;
        },
        has(target, property) {
            const index = arrayIndex(property);
            if (index !== null) return index < target.length;
            return Reflect.has(target, property) ||
                (typeof property === 'string' && namedPropertyAttribute(target, property) !== null);
        },
        ownKeys(target) {
            const element = namedNodeMapElements.get(target);
            const attributes = snapshotAttributes(element);
            const keys = attributes.map((_, index) => String(index));
            for (const name of supportedAttributeNames(element))
                if (!(name in target) && !keys.includes(name)) keys.push(name);
            for (const key of Reflect.ownKeys(target)) if (!keys.includes(key)) keys.push(key);
            return keys;
        },
        getOwnPropertyDescriptor(target, property) {
            const index = arrayIndex(property);
            if (index !== null && index < target.length)
                return { configurable: true, enumerable: true, writable: false, value: target.item(index) };
            if (typeof property === 'string' && !(property in target)) {
                const attribute = namedPropertyAttribute(target, property);
                if (attribute) return { configurable: true, enumerable: false, writable: false, value: attribute };
            }
            return Reflect.getOwnPropertyDescriptor(target, property);
        }
        });
        namedNodeMapElements.set(proxy, namedNodeMapElements.get(collection));
        return proxy;
    };
    const attributeMapFor = element => {
        const state = cacheForAttributes(element);
        return state.collection ||= namedNodeMapProxy(new NamedNodeMap(attributeConstructionToken, element));
    };

    const createAttributeFor = (ownerDocument, localName) => {
        localName = validateAttributeLocalName(String(localName));
        if (host('isHtmlDocument', nodeId(ownerDocument))) localName = localName.toLowerCase();
        return createDetachedAttribute(ownerDocument, null, null, localName);
    };
    const createAttributeNsFor = (ownerDocument, namespace, qualifiedName) => {
        const extracted = validateAndExtractAttributeName(namespace, qualifiedName);
        return createDetachedAttribute(ownerDocument, extracted.namespace, extracted.prefix, extracted.localName);
    };
    const getAttributeNodeFor = (element, qualifiedName) => attributeMapFor(element).getNamedItem(qualifiedName);
    const getAttributeNodeNsFor = (element, namespace, localName) =>
        attributeMapFor(element).getNamedItemNS(namespace, localName);
    const setAttributeNodeFor = (element, attribute) => {
        if (!(attribute instanceof Attr)) throw new TypeError('The provided value is not an Attr');
        if (attribute.ownerElement !== null && attribute.ownerElement !== element)
            throw new DOMException('The attribute is already in use', 'InUseAttributeError');
        const oldAttribute = getAttributeNodeNsFor(element, attribute.namespaceURI, attribute.localName);
        if (oldAttribute === attribute) return attribute;
        const text = trustedAttributeText(element, attribute.namespaceURI, attribute.localName, attribute.value);
        if (text !== attribute.value) attribute.value = text;
        validateCanvasAttributeSet(element, attribute.namespaceURI, attribute.localName);
        const oldValue = oldAttribute?.value ?? null;
        host('attrReplaceNs', nodeId(element), attribute.namespaceURI || '', attribute.prefix || '',
            attribute.localName, attribute.value);
        if (oldAttribute) detachAttribute(element, {
            namespace: oldAttribute.namespaceURI, localName: oldAttribute.localName, value: oldValue
        }, oldAttribute);
        attachAttribute(attribute, element);
        cacheForAttributes(element).attributes.set(attributeKey(attribute.namespaceURI, attribute.localName), attribute);
        maybeRefreshNamedProperties(element, attribute.namespaceURI, attribute.localName,
            oldValue, attribute.value);
        queueAttributeMutation(element, {
            namespace: attribute.namespaceURI, localName: attribute.localName
        }, oldValue, attribute.value);
        return oldAttribute;
    };
    const removeAttributeNodeFor = (element, attribute) => {
        if (!(attribute instanceof Attr) || attribute.ownerElement !== element ||
            getAttributeNodeNsFor(element, attribute.namespaceURI, attribute.localName) !== attribute)
            throw new DOMException('The attribute was not found', 'NotFoundError');
        const record = {
            namespace: attribute.namespaceURI,
            prefix: attribute.prefix,
            localName: attribute.localName,
            qualifiedName: attribute.name,
            value: attribute.value
        };
        host('attrRemoveNs', nodeId(element), record.namespace || '', record.localName);
        detachAttribute(element, record, attribute);
        maybeRefreshNamedProperties(element, record.namespace, record.localName, record.value, null);
        queueAttributeMutation(element, record, record.value, null);
        return attribute;
    };
