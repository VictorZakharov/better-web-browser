    const imageElementStates = new WeakMap();
    const imageStateWeakGet = Function.call.bind(WeakMap.prototype.get);
    const imageStateWeakSet = Function.call.bind(WeakMap.prototype.set);
    const imageSourceAttribute = (element, name) =>
        __hostCall('attrGetNs', imageStateWeakGet(nodeHandles, element), '', name);
    const imageElementSource = element => {
        return __hostCall('imageElementSource', imageStateWeakGet(nodeHandles, element)) || '';
    };
    // HTML's fragment parser uses the insertion site's context, not a generic div.
    const parseContextualHtml = (context, markup) => {
        if (!(context instanceof Element) ||
            (context.namespaceURI === htmlNamespace && context.localName === 'html'))
            context = document.createElement('body');
        return wrap(host('parseHtmlFragment', nodeId(context), String(markup)));
    };
    const resetImageElementState = element => imageElementStates.delete(element);
    const updateImageElementState = (element, complete, naturalWidth, naturalHeight, broken = false) => {
        imageStateWeakSet(imageElementStates, element, {
            source: imageElementSource(element),
            complete: !!complete,
            broken,
            naturalWidth: Math.max(0, Number(naturalWidth) || 0),
            naturalHeight: Math.max(0, Number(naturalHeight) || 0),
        });
    };
    const imageElementState = element => {
        const source = imageElementSource(element);
        const metadata = __hostCall('imageElementMetadata', imageStateWeakGet(nodeHandles, element));
        if (metadata) return {source, complete:true, broken:false,
            naturalWidth:metadata[1], naturalHeight:metadata[2]};
        const state = imageStateWeakGet(imageElementStates, element);
        if (state?.source === source) return state;
        return {
            source,
            complete: imageSourceAttribute(element, 'src') === null && !imageSourceAttribute(element, 'srcset'),
            broken: false,
            naturalWidth: 0,
            naturalHeight: 0,
        };
    };
    // A rendered image reports its used content-box size in CSS pixels. Otherwise
    // the dimension attribute contributes even before resource completion, and a
    // loaded image supplies the unsized fallback.
    // https://html.spec.whatwg.org/multipage/embedded-content.html#dom-img-width
    const renderedImageDimension = (element, name) => {
        const rect = host('layoutBoxRect', nodeId(element));
        if (!Array.isArray(rect)) return null;
        const style = getComputedStyle(element);
        const [start, end] = name === 'width' ? ['Left', 'Right'] : ['Top', 'Bottom'];
        const edge = side => (Number.parseFloat(style[`border${side}Width`]) || 0) +
            (Number.parseFloat(style[`padding${side}`]) || 0);
        const zoom = host('effectiveZoom', nodeId(element)) || 1;
        const size = rect[name === 'width' ? 2 : 3] / zoom - edge(start) - edge(end);
        return Math.max(0, Math.round(size));
    };
    const imageDimension = (element, name) => {
        const rendered = element.isConnected ? renderedImageDimension(element, name) : null;
        if (rendered !== null) return rendered;
        const raw = element.getAttribute(name);
        if (raw !== null && /^\s*\d+\s*$/.test(raw)) return Number(raw.trim()) >>> 0;
        return imageElementState(element)[name === 'width' ? 'naturalWidth' : 'naturalHeight'];
    };
    const setImageDimension = (element, name, value) => {
        const number = Number(value);
        element.setAttribute(name, String(Number.isFinite(number) ? Math.max(0, Math.trunc(number)) : 0));
    };

    class Element extends Node {
        get tagName() { return this.__nodeName; }
        get localName() { return this.__localName; }
        get namespaceURI() { return this.__namespaceURI; }
        get prefix() { return host('prefix', nodeId(this)); }
        get previousElementSibling() { return elementSibling(this, false); }
        get nextElementSibling() { return elementSibling(this, true); }
        get id() { return this.getAttribute('id') || ''; }
        set id(value) { this.setAttribute('id', value); }
        get slot() { return this.getAttribute('slot') || ''; }
        set slot(value) { this.setAttribute('slot', value); }
        get className() { return this.getAttribute('class') || ''; }
        set className(value) { this.setAttribute('class', value); }
        get classList() { return this.__classList ||= new DOMTokenList(this, 'class'); }
        // CSS Shadow Module: [SameObject, PutForwards=value] DOMTokenList.
        get part() { return this.__part ||= new DOMTokenList(this, 'part'); }
        set part(value) { this.part.value = value; }
        get style() { return this.__style ||= styleProxy(this); }
        // ElementCSSInlineStyle declares [PutForwards=cssText]. Assigning `element.style`
        // therefore updates the existing declaration instead of replacing the same-object value.
        set style(value) { this.style.cssText = value; }
        attachShadow(init) {
            if (init == null) throw new TypeError('attachShadow requires an options dictionary');
            init = Object(init);
            const mode = String(init.mode);
            if (mode !== 'open' && mode !== 'closed') throw new TypeError('mode must be open or closed');
            const slotAssignment = init.slotAssignment === undefined ? 'named' : String(init.slotAssignment);
            if (slotAssignment !== 'named' && slotAssignment !== 'manual')
                throw new TypeError('Invalid slot assignment mode');
            const validBuiltIn = new Set([
                'article', 'aside', 'blockquote', 'body', 'div', 'footer', 'h1', 'h2', 'h3',
                'h4', 'h5', 'h6', 'header', 'main', 'nav', 'p', 'section', 'span'
            ]).has(this.localName);
            const validCustomName = validCustomElementName(this.localName);
            if (this.namespaceURI !== htmlNamespace || (!validBuiltIn && !validCustomName))
                throw new DOMException('This element cannot host a shadow tree', 'NotSupportedError');
            const delegatesFocus = !!init.delegatesFocus;
            const serializable = !!init.serializable;
            const clonable = !!init.clonable;
            const registry = registryForShadowInit(this.ownerDocument, init);
            const registryIsGlobal = registry !== null && !registryStates.get(registry).scoped;
            const existing = shadowRootForTraversal(this);
            const reused = existing && existing.mode === mode &&
                host('shadowDeclarative', nodeId(existing));
            const removed = reused ? [...existing.childNodes] : [];
            for (const child of removed) iteratorPreRemove(child);
            retainDetachedNode(this);
            const root = wrap(host('attachShadow', nodeId(this), mode, delegatesFocus,
                serializable, clonable, slotAssignment, registryIsGlobal, registry === null));
            if (!root) throw new DOMException('This element already hosts a shadow tree', 'NotSupportedError');
            if (!reused) rememberShadowRegistry(root, registry);
            if (reused && root === existing && removed.length) {
                repairDetachedFocus();
                for (let index = removed.length - 1; index >= 0; index--)
                    rangeAfterRemovingNode(removed[index], root, index);
                markChildCollectionsChanged(root);
                queueMutationRecord(root, 'childList', { removedNodes: removed });
                if (root.isConnected) for (const child of removed) disconnectElementTree(child);
            }
            return root;
        }
        get shadowRoot() { return wrap(host('shadowRoot', nodeId(this))); }
        get customElementRegistry() { return elementRegistryFor(this); }
        get innerHTML() { return host('innerHtmlGet', nodeId(this)); }
        set innerHTML(value) {
            replaceElementInnerHtml(this, trustedText('TrustedHTML', value ?? '', 'Element innerHTML'));
        }
        get outerHTML() { return host('outerHtmlGet', nodeId(this)); }
        set outerHTML(value) {
            value = trustedText('TrustedHTML', value ?? '', 'Element outerHTML');
            const parent = this.parentNode;
            if (!parent) return;
            if (parent instanceof Document)
                throw new DOMException('Cannot replace a document child with outerHTML', 'NoModificationAllowedError');
            parent.replaceChild(parseContextualHtml(parent, value), this);
        }
        getAttribute(name) {
            name = normalizedQualifiedName(this, name);
            return attributeText(this, name);
        }
        getAttributeNS(namespace, localName) {
            namespace = normalizedNamespace(namespace);
            return host('attrGetNs', nodeId(this), namespace || '', String(localName));
        }
        setAttribute(name, value) {
            name = normalizedQualifiedName(this, validateAttributeLocalName(String(name)));
            setAttributeValueInternal(this, name, trustedAttributeText(this, null, name, value));
        }
        setAttributeNS(namespace, qualifiedName, value) {
            const extracted = validateAndExtractAttributeName(namespace, qualifiedName);
            value = trustedAttributeText(this, extracted.namespace, extracted.localName, value);
            validateCanvasAttributeSet(this, extracted.namespace, extracted.localName);
            const transitionBefore = extracted.namespace === null ?
                transitionBeforeAttributeChange(this, extracted.localName, value) : null;
            const record = host('attrSetNs', nodeId(this), extracted.namespace || '',
                extracted.prefix || '', extracted.localName, value);
            transitionAfterAttributeChange(this, transitionBefore);
            const oldValue = record?.value ?? null;
            const current = record ? { ...record, value } : { ...extracted, value };
            if (this.localName === 'img' && current.namespace === null &&
                (current.localName === 'src' || current.localName === 'srcset'))
                resetImageElementState(this);
            queueAttributeMutation(this, current, oldValue, value);
            maybeRefreshNamedProperties(this, current.namespace, current.localName, oldValue, value);
            if (current.namespace === null) maybeRefreshPatternVerdict(this, current.localName);
        }
        removeAttribute(name) {
            name = normalizedQualifiedName(this, name);
            const transitionBefore = transitionBeforeAttributeChange(this, name);
            const record = host('attrRemove', nodeId(this), name);
            if (!record) return;
            transitionAfterAttributeChange(this, transitionBefore);
            if (this.localName === 'img' &&
                (record.localName === 'src' || record.localName === 'srcset'))
                resetImageElementState(this);
            detachCachedAttribute(this, record);
            queueAttributeMutation(this, record, record.value, null);
            maybeRefreshNamedProperties(this, record.namespace, record.localName, record.value, null);
            maybeRefreshPatternVerdict(this, record.localName);
        }
        removeAttributeNS(namespace, localName) {
            namespace = normalizedNamespace(namespace);
            localName = String(localName);
            const transitionBefore = namespace === null ?
                transitionBeforeAttributeChange(this, localName) : null;
            const record = host('attrRemoveNs', nodeId(this), namespace || '', localName);
            if (!record) return;
            transitionAfterAttributeChange(this, transitionBefore);
            if (this.localName === 'img' && record.namespace === null &&
                (record.localName === 'src' || record.localName === 'srcset'))
                resetImageElementState(this);
            detachCachedAttribute(this, record);
            queueAttributeMutation(this, record, record.value, null);
            maybeRefreshNamedProperties(this, record.namespace, record.localName, record.value, null);
            if (record.namespace === null) maybeRefreshPatternVerdict(this, record.localName);
        }
        hasAttribute(name) { return attributeText(this, normalizedQualifiedName(this, name)) !== null; }
        hasAttributeNS(namespace, localName) {
            namespace = normalizedNamespace(namespace);
            return host('attrHasNs', nodeId(this), namespace || '', String(localName));
        }
        hasAttributes() { return this.attributes.length !== 0; }
        toggleAttribute(name, force) {
            name = normalizedQualifiedName(this, validateAttributeLocalName(String(name)));
            const present = this.hasAttribute(name);
            if (force === true || (!present && force !== false)) { this.setAttribute(name, ''); return true; }
            if (present) this.removeAttribute(name);
            return false;
        }
        getAttributeNames() {
            return attributeRecords(this).map(record => record.qualifiedName);
        }
        get attributes() { return attributeMapFor(this); }
        getAttributeNode(qualifiedName) { return getAttributeNodeFor(this, qualifiedName); }
        getAttributeNodeNS(namespace, localName) { return getAttributeNodeNsFor(this, namespace, localName); }
        setAttributeNode(attribute) { return setAttributeNodeFor(this, attribute); }
        setAttributeNodeNS(attribute) { return setAttributeNodeFor(this, attribute); }
        removeAttributeNode(attribute) { return removeAttributeNodeFor(this, attribute); }
        matches(selector) { return host('matches', nodeId(this), String(selector)); }
        closest(selector) { return wrap(host('closest', nodeId(this), String(selector))); }
        getElementsByTagName(name) { return tagNameCollection(this, String(name)); }
        getElementsByClassName(name) {
            return selectorCollection(this, '.' + String(name).trim().replace(/\s+/g, '.'));
        }
        insertAdjacentHTML(position, html) {
            html = trustedText('TrustedHTML', html, 'Element insertAdjacentHTML');
            position = String(position).replace(/[A-Z]/g, c => c.toLowerCase());
            if (!['beforebegin', 'afterbegin', 'beforeend', 'afterend'].includes(position))
                throw new DOMException('Invalid adjacent insertion position', 'SyntaxError');
            const outside = position === 'beforebegin' || position === 'afterend';
            const parent = this.parentNode;
            if (outside && (!parent || parent instanceof Document))
                throw new DOMException('Cannot insert adjacent to a document child or detached element',
                    'NoModificationAllowedError');
            const fragment = parseContextualHtml(outside ? parent : this, html);
            if (position === 'beforebegin') parent.insertBefore(fragment, this);
            else if (position === 'afterbegin') this.insertBefore(fragment, this.firstChild);
            else if (position === 'beforeend') this.appendChild(fragment);
            else parent.insertBefore(fragment, this.nextSibling);
        }
        get href() { const value = this.getAttribute('href'); return value == null ? '' : host('resolveUrl', value); }
        set href(value) { this.setAttribute('href', value); }
        get src() { const value = this.getAttribute('src'); return value == null ? '' : host('resolveUrl', value); }
        set src(value) { this.setAttribute('src', value); }
        get value() { return this.getAttribute('value') || ''; }
        set value(value) { this.setAttribute('value', value); }
        get name() { return this.getAttribute('name') || ''; }
        set name(value) { this.setAttribute('name', value); }
        get type() { return this.getAttribute('type') || ''; }
        set type(value) { this.setAttribute('type', value); }
        get disabled() { return attributeText(this, 'disabled') !== null; }
        set disabled(value) { this.toggleAttribute('disabled', !!value); }
        get hidden() { return attributeText(this, 'hidden') !== null; }
        set hidden(value) { this.toggleAttribute('hidden', !!value); }
        get dataset() {
            const element = this;
            return new Proxy({}, {
                get(_, property) { return element.getAttribute('data-' + String(property).replace(/[A-Z]/g, match => '-' + match.toLowerCase())); },
                set(_, property, value) { element.setAttribute('data-' + String(property).replace(/[A-Z]/g, match => '-' + match.toLowerCase()), value); return true; }
            });
        }
        get contentWindow() {
            return navigableContainer(this) ? host('frameWindow', nodeId(this), this) : null;
        }
        get contentDocument() {
            return navigableContainer(this) ? host('frameDocument', nodeId(this), this) : null;
        }
        click() {
            if (this.__clicking || this.matches(':disabled')) return;
            this.__clicking = true;
            let allowed;
            try { allowed = this.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, composed: true })); }
            finally { this.__clicking = false; }
            if (allowed && this.localName === 'summary') {
                const details = this.parentElement;
                const firstSummary = Array.from(details?.children || [])
                    .find(child => child.localName === 'summary');
                if (details instanceof HTMLDetailsElement && firstSummary === this) details.open = !details.open;
            }
        }
        focus(options) { focusElement(this, options); }
        blur() { blurElement(this); }
    }
    installParentNodeMembers(Element.prototype);
    installChildNodeMembers(Element.prototype);

    class SVGAnimatedString {
        constructor(element, attribute) {
            this.__element = element;
            this.__attribute = attribute;
        }
        get baseVal() { return this.__element.getAttribute(this.__attribute) || ''; }
        set baseVal(value) { this.__element.setAttribute(this.__attribute, String(value)); }
        get animVal() { return this.baseVal; }
    }
    class SVGElement extends Element {
        get className() {
            return this.__className ||= new SVGAnimatedString(this, 'class');
        }
        set className(value) { this.__classNameValue.baseVal = value; }
        get __classNameValue() {
            return this.__className ||= new SVGAnimatedString(this, 'class');
        }
        get ownerSVGElement() {
            let ancestor = this.parentElement;
            while (ancestor && !(ancestor instanceof SVGSVGElement)) ancestor = ancestor.parentElement;
            return ancestor;
        }
        get viewportElement() { return this.ownerSVGElement; }
    }
    class SVGSVGElement extends SVGElement {}
    installEventHandlerAttributes(SVGElement.prototype);
