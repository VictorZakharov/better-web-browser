    const htmlNamespace = 'http://www.w3.org/1999/xhtml';
    const svgNamespace = 'http://www.w3.org/2000/svg';
    const knownHtmlElements = new Set((
        'html head title base link meta style body article section nav aside h1 h2 h3 h4 h5 h6 ' +
        'hgroup header footer address p hr pre blockquote ol ul menu li dl dt dd figure figcaption ' +
        'main search div a em strong small s cite q dfn abbr ruby rt rp data time code var samp kbd ' +
        'sub sup i b u mark bdi bdo span br wbr ins del picture source img iframe embed object video ' +
        'audio track map area table caption colgroup col tbody thead tfoot tr td th form label input ' +
        'button select datalist optgroup option textarea output progress meter fieldset legend details ' +
        'summary dialog script noscript template slot canvas acronym applet basefont bgsound big blink ' +
        'center content dir font frame frameset image keygen marquee menuitem nobr noembed noframes ' +
        'param plaintext rb rtc shadow spacer strike tt xmp'
    ).split(/\s+/));
    const headingElements = new Set(['h1', 'h2', 'h3', 'h4', 'h5', 'h6']);
    const htmlElementConstructor = localName => {
        if (localName === 'body') return HTMLBodyElement;
        if (localName === 'frameset') return HTMLFrameSetElement;
        if (localName === 'div') return HTMLDivElement;
        if (localName === 'html') return HTMLHtmlElement;
        if (localName === 'p') return HTMLParagraphElement;
        if (localName === 'pre' || localName === 'listing' || localName === 'xmp') return HTMLPreElement;
        if (headingElements.has(localName)) return HTMLHeadingElement;
        if (localName === 'span') return HTMLSpanElement;
        if (localName === 'ul') return HTMLUListElement;
        if (localName === 'br') return HTMLBRElement;
        if (localName === 'hr') return HTMLHRElement;
        if (localName === 'title') return HTMLTitleElement;
        if (localName === 'meta') return HTMLMetaElement;
        if (localName === 'style') return HTMLStyleElement;
        if (localName === 'link') return HTMLLinkElement;
        if (localName === 'time') return HTMLTimeElement;
        if (localName === 'data') return HTMLDataElement;
        if (localName === 'a') return HTMLAnchorElement;
        if (localName === 'details') return HTMLDetailsElement;
        if (localName === 'dialog') return HTMLDialogElement;
        if (localName === 'script') return HTMLScriptElement;
        if (localName === 'img') return HTMLImageElement;
        if (localName === 'picture') return HTMLPictureElement;
        if (localName === 'source') return HTMLSourceElement;
        if (localName === 'iframe') return HTMLIFrameElement;
        if (localName === 'video') return HTMLVideoElement;
        if (localName === 'audio') return HTMLAudioElement;
        if (localName === 'track') return HTMLTrackElement;
        if (localName === 'canvas') return HTMLCanvasElement;
        if (localName === 'input') return HTMLInputElement;
        if (localName === 'textarea') return HTMLTextAreaElement;
        if (localName === 'ol') return HTMLOrderedListElement;
        if (localName === 'select') return HTMLSelectElement;
        if (localName === 'option') return HTMLOptionElement;
        if (localName === 'button') return HTMLButtonElement;
        if (localName === 'label') return HTMLLabelElement;
        if (localName === 'fieldset') return HTMLFieldSetElement;
        if (localName === 'datalist') return HTMLDataListElement;
        if (localName === 'output') return HTMLOutputElement;
        if (localName === 'object') return HTMLObjectElement;
        if (localName === 'progress') return HTMLProgressElement;
        if (localName === 'meter') return HTMLMeterElement;
        if (localName === 'template') return HTMLTemplateElement;
        if (localName === 'slot') return HTMLSlotElement;
        if (localName === 'form') return HTMLFormElement;
        const table = tableElementConstructor(localName);
        if (table) return table;
        return knownHtmlElements.has(localName) || localName.includes('-')
            ? HTMLElement
            : HTMLUnknownElement;
    };
    let throwOnDynamicMarkupInsertion = 0;
    const documentDefaultViews = new WeakMap();
    const documentReadiness = new WeakMap();
    const documentCollections = new WeakMap();
    const documentCollection = (document, name, selector) => {
        let collections = documentCollections.get(document);
        if (!collections) {
            collections = new Map();
            documentCollections.set(document, collections);
        }
        if (!collections.has(name)) collections.set(name, selectorCollection(document, selector));
        return collections.get(name);
    };
    function pointElements(document, x, y) {
        if (!(document instanceof Document) && !(document instanceof ShadowRoot))
            throw new TypeError('Illegal invocation');
        const owner = document instanceof Document ? document : document.ownerDocument;
        const px = Number(x), py = Number(y), view = owner.defaultView;
        if (!Number.isFinite(px) || !Number.isFinite(py))
            throw new TypeError('Point coordinates must be finite numbers');
        if (!view || px < 0 || py < 0 ||
            px > view.innerWidth || py > view.innerHeight) return [];
        const result = [];
        for (let node of host('elementsAtPoint', nodeId(owner),
            px + view.scrollX, py + view.scrollY).map(wrap)) {
            // A point query cannot expose a nested shadow tree from an outer root.
            while (node && node.getRootNode() !== document) {
                const tree = node.getRootNode();
                node = tree instanceof ShadowRoot ? tree.host : null;
            }
            if (node && result[result.length - 1] !== node) result.push(node);
        }
        if (document instanceof Document) {
            const root = document.documentElement;
            if (root && result[result.length - 1] !== root) result.push(root);
        }
        return result;
    }
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
    const writeMarkup = (target, parts, sink, end) => {
        const trusted = parts.every(part => isTrustedText(part, 'TrustedHTML'));
        let text = parts.map(value => {
            if (typeof value === 'symbol') throw new TypeError('Cannot convert a Symbol to a string');
            return String(value);
        }).join('');
        if (!trusted) text = trustedText('TrustedHTML', text, sink);
        text += end;
        checkDynamicMarkupTarget(target);
        if (writeIntoActiveParser(target, text)) return;
        if (host('ignoreDestructiveWrite')) return;
        openDocumentStream(target);
        writeIntoActiveParser(target, text);
    };
    class Document extends Node {
        constructor(id = 0, ...metadata) {
            super(Number(id) || host('createDocument', '', ''), ...metadata);
            cache.set(nodeId(this), this);
            documentReadiness.set(this, host('isPrimaryDocument', nodeId(this)) ? 'loading' : 'complete');
            this._currentScript = null;
        }
        get activeElement() { return activeElementForRoot(this); }
        get customElementRegistry() { return documentRegistryFor(this); }
        createElement(name, options) {
            name = String(name);
            if (!validElementLocalName(name))
                throw new DOMException('The element name is invalid', 'InvalidCharacterError');
            const registry = registryForCreationOptions(this, options);
            const element = wrap(host('createElement', nodeId(this), name));
            rememberCreatedScript(element, name);
            rememberElementRegistry(element, registry);
            return maybeUpgradeCustomElement(element, true);
        }
        createElementNS(namespace, name, options) {
            namespace = namespace == null ? '' : String(namespace);
            name = String(name);
            validateElementQualifiedName(namespace, name);
            const registry = registryForCreationOptions(this, options);
            const element = wrap(host('createElementNS', nodeId(this), namespace, name));
            rememberCreatedScript(element, name);
            rememberElementRegistry(element, registry);
            return maybeUpgradeCustomElement(element, true);
        }
        createTextNode(text) { return wrap(host('createText', nodeId(this), String(text))); }
        createComment(text) { return wrap(host('createComment', nodeId(this), String(text))); }
        createDocumentFragment() { return wrap(host('createDocumentFragment', nodeId(this))); }
        createTreeWalker(root, whatToShow = NodeFilter.SHOW_ALL, filter = null) {
            if (!(isNode(root))) throw new TypeError('createTreeWalker requires a Node root');
            return new TreeWalker(treeWalkerToken, root, whatToShow, filter);
        }
        createNodeIterator(root, whatToShow = NodeFilter.SHOW_ALL, filter = null) {
            if (!(isNode(root))) throw new TypeError('createNodeIterator requires a Node root');
            return new NodeIterator(nodeIteratorToken, root, whatToShow, filter);
        }
        createAttribute(localName) { return createAttributeFor(this, localName); }
        createAttributeNS(namespace, qualifiedName) { return createAttributeNsFor(this, namespace, qualifiedName); }
        importNode(node, options = false) {
            if (!(isNode(node))) throw new TypeError('importNode requires a Node');
            if (node instanceof Document || node instanceof ShadowRoot)
                throw new DOMException('Documents and shadow roots cannot be imported', 'NotSupportedError');
            const { deep, fallback } = importRegistryOptions(this, options);
            const imported = wrap(host('importNode', nodeId(this), nodeId(node), deep));
            if (!imported) throw new DOMException('Documents cannot be imported', 'NotSupportedError');
            transferClonedRegistries(node, imported, this, fallback);
            rememberClonedScripts(node, imported);
            upgradeCustomElementTree(imported);
            return imported;
        }
        adoptNode(node) {
            if (!(isNode(node))) throw new TypeError('adoptNode requires a Node');
            if (node instanceof Document)
                throw new DOMException('Documents cannot be adopted', 'NotSupportedError');
            if (node instanceof ShadowRoot)
                throw new DOMException('Shadow roots cannot be adopted directly', 'HierarchyRequestError');
            const oldDocument = node.ownerDocument;
            const oldParent = node.parentNode;
            const wasConnected = node.isConnected;
            retainDetachedNode(node);
            if (oldDocument !== this || oldParent) captureRegistryTree(node);
            if (oldParent) iteratorPreRemove(node);
            if (wasConnected) disconnectElementTree(node);
            const adopted = wrap(host('adoptNode', nodeId(this), nodeId(node)));
            if (!adopted) throw new DOMException('The node cannot be adopted', 'NotSupportedError');
            if (wasConnected) repairDetachedFocus();
            markChildCollectionsChanged(oldParent);
            if (oldDocument !== this) adoptCustomElementTree(adopted, oldDocument, this);
            return adopted;
        }
        // Legacy interface names: https://dom.spec.whatwg.org/#dom-document-createevent
        createEvent(type) {
            const interfaceName = String(type).toLowerCase();
            const event = interfaceName === 'customevent' ? new CustomEvent('') :
                interfaceName === 'beforeunloadevent' ? new BeforeUnloadEvent(beforeUnloadConstructionToken) :
                interfaceName === 'storageevent' ? new StorageEvent('') :
                interfaceName === 'messageevent' ? new MessageEvent('') :
                interfaceName === 'uievent' || interfaceName === 'uievents' ? new UIEvent('') :
                interfaceName === 'mouseevent' || interfaceName === 'mouseevents' ? new MouseEvent('') :
                interfaceName === 'focusevent' ? new FocusEvent('') :
                interfaceName === 'keyboardevent' ? new KeyboardEvent('') :
                interfaceName === 'dragevent' ? new DragEvent('') : new Event('');
            event.__initialized = false;
            return event;
        }
        getElementById(id) { return wrap(host('byId', nodeId(this), String(id))); }
        elementFromPoint(x, y) {
            if (arguments.length < 2) throw new TypeError('elementFromPoint requires two coordinates');
            return pointElements(this, x, y)[0] || null;
        }
        elementsFromPoint(x, y) {
            if (arguments.length < 2) throw new TypeError('elementsFromPoint requires two coordinates');
            return pointElements(this, x, y);
        }
        getElementsByTagName(name) { return tagNameCollection(this, String(name)); }
        getElementsByClassName(name) {
            return selectorCollection(this, '.' + String(name).trim().replace(/\s+/g, '.'));
        }
        getElementsByName(name) { return this.querySelectorAll('[name="' + String(name).replace(/"/g, '\\"') + '"]'); }
        // These document collections are live and retain identity as required by HTML.
        // https://html.spec.whatwg.org/multipage/dom.html#dom-document-scripts
        get images() { return documentCollection(this, 'images', 'img'); }
        get embeds() { return documentCollection(this, 'embeds', 'embed'); }
        get plugins() { return this.embeds; }
        get links() { return documentCollection(this, 'links', 'a[href],area[href]'); }
        get forms() { return documentCollection(this, 'forms', 'form'); }
        get scripts() { return documentCollection(this, 'scripts', 'script'); }
        get documentElement() { return this.children[0] || null; }
        get doctype() { return wrap(host('doctype', nodeId(this))); }
        get head() { return wrap(host('documentHead', nodeId(this))); }
        get body() { return wrap(host('documentBody', nodeId(this))); }
        get title() { return documentTitleValue(this); }
        set title(value) { setDocumentTitleValue(this, value); }
        get URL() { return host('documentUrl', nodeId(this)); }
        get documentURI() { return this.URL; }
        get baseURI() {
            if (host('isPrimaryDocument', nodeId(this))) return host('apiBaseUrl');
            const base = this.querySelector('base[href]');
            try { return base ? host('strictResolveUrl', base.getAttribute('href'), this.URL) : this.URL; }
            catch (_) { return this.URL; }
        }
        get location() { return this.defaultView?.location || null; }
        set location(value) { if (this.defaultView) this.defaultView.location.href = String(value); }
        get currentScript() { return this._currentScript; }
        get defaultView() {
            return documentDefaultViews.get(this) ||
                (host('isPrimaryDocument', nodeId(this)) ? windowObject : null);
        }
        get implementation() { return implementationFor(this); }
        write(...parts) { writeMarkup(this, parts, 'Document write', ''); }
        writeln(...parts) { writeMarkup(this, parts, 'Document writeln', '\n'); }
        open(...args) {
            if (args.length >= 3) {
                if (!(this instanceof Document)) throw new TypeError('Illegal invocation');
                if (!this.defaultView) throw new DOMException('This document has no window', 'InvalidAccessError');
                throw new DOMException('Opening auxiliary browsing contexts is not supported', 'NotSupportedError');
            }
            checkDynamicMarkupTarget(this);
            return openDocumentStream(this);
        }
        close() {
            checkDynamicMarkupTarget(this);
            if (host('documentClose', nodeId(this))) pumpDocumentParser(this, true);
        }
        hasFocus() { return true; }
        get hidden() { return false; }
        get visibilityState() { return 'visible'; }
        get compatMode() { return host('documentCompatMode', nodeId(this)); }
        get characterSet() { return host('documentCharacterSet', nodeId(this)); }
        get charset() { return this.characterSet; }
        get inputEncoding() { return this.characterSet; }
        get contentType() { return host('documentContentType', nodeId(this)); }
        get domain() { return host('documentDomain'); }
        // Like Chrome, agent clusters are keyed by origin: a valid assignment is accepted but
        // changes nothing (https://html.spec.whatwg.org/multipage/browsers.html#dom-document-domain).
        set domain(value) {
            if (!this.defaultView || !host('mayUseDocumentDomain', String(value)))
                throw new DOMException('The domain is not a suffix of this page\'s domain', 'SecurityError');
        }
        // Documents without a browsing context are cookie-averse (HTML resource metadata).
        get cookie() { return this.defaultView ? host('cookieGet') : ''; }
        set cookie(value) { if (this.defaultView) host('cookieSet', String(value)); }
    }
    class XMLDocument extends Document {}
    installParentNodeMembers(Document.prototype);
    globalThis.__setCurrentScript = id => {
        const previous = document._currentScript;
        const next = wrap(id);
        // Classic scripts in shadow trees do not expose themselves through
        // document.currentScript. Use native root identity, not author-overridable
        // getRootNode() or a page-callable raw-ID Document method.
        const root = next && host('rootNode', nodeId(next), false);
        document._currentScript = root && host('shadowHost', root) ? null : next;
        return previous ? nodeId(previous) : 0;
    };
    globalThis.__dispatchNodeEvent = (id, type) => {
        const target = wrap(id);
        if (target) applyNative(nativeEventDispatch, target,
            [markTrusted(new Event(String(type)))]);
    };
    queuePolicyViolation = (node, init) => {
        // CSP reports after the responsible script's task has completed. A removed
        // element reports at Document so the violation is not silently lost.
        setTimeout(() => {
            const id = nodeId(node);
            const root = id && host('rootNode', id, true);
            const target = root && host('nodeType', root) === 9 ? node : document;
            applyNative(nativeEventDispatch, target,
                [markTrusted(new SecurityPolicyViolationEvent(
                    'securitypolicyviolation', { ...init, bubbles: true, composed: true }))]);
        }, 0);
    };
    trustedTypesHooks.report = init => queuePolicyViolation(document, init);
    globalThis.__queuePolicyViolation = (id, payload) =>
        queuePolicyViolation(wrap(id), JSON.parse(payload));
    // `ids` lists the new elements that need wrappers now (`needs_parser_wrapper`), and `names`
    // the window named properties that parsed elements can add. Parser insertions only add
    // names; a removal, or a caller without `names`, checks every name.
    const parserDomChanged = (ids, mutations = [], names = null) => {
        parserCollectionEpoch++;
        repairDetachedFocus();
        for (const record of mutations) {
            for (const id of [...record.added, ...record.removed]) invalidateMutationAncestors(wrap(id));
            queueMutationRecord(wrap(record.target), record.type, {
                addedNodes: record.added.map(wrap), removedNodes: record.removed.map(wrap),
                previousSibling: wrap(record.previous), nextSibling: wrap(record.next),
                attributeName: record.name, attributeNamespace: record.namespace,
                oldValue: record.oldValue
            }, record.ancestors.map(wrap));
        }
        for (const id of String(ids).split(',').filter(Boolean).map(Number)) {
            // These IDs originate in the parser, including descendants of closed
            // roots. Read their type/name natively before exposing a wrapper to
            // author-replaceable instanceof or DOM getters.
            const type = host('nodeType', id);
            const localName = type === 1 ? host('localName', id) : null;
            const node = wrap(id);
            if (type === 1)
                registerShadowRootForTraversal(node, host('shadowRootForTraversal', id), true);
            if (navigableContainer(node)) host('frameWindow', id, node);
            if (type === 1) maybeUpgradeCustomElement(node, false, true);
        }
        refreshParserEventHandlerAttributes();
        if (names && !mutations.some(record => record.removed.length))
            refreshWindowNamedPropertyValues(names, true);
        else refreshWindowNamedProperties();
    };
    globalThis.__parserDomChanged = parserDomChanged;
    installEventHandlerAttributes(Document.prototype);

    function wrap(id) {
        id = Number(id) || 0;
        if (!id) return null;
        if (cache.has(id)) return cache.get(id);
        retainTreeOfNodeId(id);
        if (cache.has(id)) return cache.get(id);
        const existing = host('nodeWrapper', id);
        if (existing) {
            cache.set(id, existing);
            nodeHandles.set(existing, id);
            return existing;
        }
        const metadata = host('nodeMetadata', id).split('\u001f');
        const type = Number(metadata[0]);
        let node;
        if (type === 9) node = new Document(id, type, metadata[1], null, null);
        else if (type === 1) {
            const namespace = metadata[3] || null;
            const Constructor = namespace === htmlNamespace
                ? htmlElementConstructor(metadata[2])
                : namespace === svgNamespace
                    ? metadata[2] === 'svg' ? SVGSVGElement :
                        svgElementInterfaces[metadata[2]] || SVGElement
                    : Element;
            node = Constructor === HTMLTitleElement
                ? new HTMLTitleElement(id, type, metadata[1], metadata[2], namespace, htmlTitleConstructionToken)
                : new Constructor(id, type, metadata[1], metadata[2] || null, namespace);
        }
        else if (type === 10) node = new DocumentType(id, type, metadata[1], null, null);
        else if (type === 11) node = metadata[4] === 'shadow'
            ? new ShadowRoot(id, type, metadata[1], null, null, shadowRootConstructionToken)
            : new DocumentFragment(id, type, metadata[1], null, null, nodeConstructionToken);
        else if (type === 4) node = new CDATASection(id, type, metadata[1], null, null, nodeConstructionToken);
        else if (type === 7) node = new ProcessingInstruction(id, type, metadata[1], null, null);
        else if (type === 8) node = new Comment(id, type, metadata[1], null, null, nodeConstructionToken);
        else node = new Text(id, type, metadata[1], null, null, nodeConstructionToken);
        // Only this native-metadata-backed factory may populate the private
        // cache. Public Node construction arguments are not a trusted source.
        nativeNodeMetadata.set(node, {
            type, localName: metadata[2] || null, namespaceURI: metadata[3] || null
        });
        cache.set(id, node);
        if (type === 1) registerShadowRootForTraversal(node, Number(metadata[6]));
        if (metadata[5] === 'handlers') initializeEventHandlerAttributes(node);
        return node;
    }

    const document = wrap(host('document'));
