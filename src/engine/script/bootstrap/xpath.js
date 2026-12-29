    // DOM's XPath interfaces. https://dom.spec.whatwg.org/#xpath
    {
        const { axes, inDocumentOrder, rootOf, isAttribute } = xpathNodes;
        const { string, number, boolean, compare } = xpathValues;
        const HTML_NAMESPACE = 'http://www.w3.org/1999/xhtml';
        const REVERSED = new Set(['ancestor', 'ancestor-or-self', 'preceding', 'preceding-sibling']);
        const TYPES = { text: [3, 4], comment: [8], 'processing-instruction': [7] };
        const arithmetic = {
            '+': (left, right) => left + right, '-': (left, right) => left - right,
            '*': (left, right) => left * right, div: (left, right) => left / right, mod: (left, right) => left % right
        };
        // Resolves prefixes and checks calls once, so that a bad expression fails when it is created.
        const prepare = (tree, resolve) => {
            if (tree === null || typeof tree !== 'object') return;
            if (tree.kind === 'call') {
                const [least, most] = xpathFunctions[tree.name] ?? [];
                if (least === undefined || tree.args.length < least || (most !== null && tree.args.length > most))
                    throw new DOMException(`Invalid XPath call of '${tree.name}'`, 'SyntaxError');
            }
            for (const step of tree.steps ?? []) {
                if (step.test.prefix !== undefined) {
                    step.test.namespace = resolve(step.test.prefix);
                    if (!step.test.namespace)
                        throw new DOMException(`Unknown XPath prefix '${step.test.prefix}'`, 'NamespaceError');
                }
                step.predicates.forEach(predicate => prepare(predicate, resolve));
            }
            for (const part of [tree.left, tree.right, tree.value, tree.start]) prepare(part, resolve);
            for (const part of [...tree.args ?? [], ...tree.parts ?? [], ...tree.predicates ?? []]) prepare(part, resolve);
        };
        const matcher = (axis, test) => {
            if (test.type === 'node') return () => true;
            if (test.type) return node => TYPES[test.type].includes(node.nodeType)
                && (test.target === undefined || node.target === test.target);
            const kind = axis === 'attribute' ? 2 : 1;
            const { name, namespace } = test;
            if (name === '*') return node => node.nodeType === kind
                && (namespace === undefined || node.namespaceURI === namespace);
            if (namespace !== undefined) return node => node.nodeType === kind
                && node.localName === name && node.namespaceURI === namespace;
            // In an HTML document, a name without a prefix means an HTML element and ignores case.
            const lower = name.toLowerCase();
            return node => {
                if (node.nodeType !== kind) return false;
                const element = kind === 2 ? node.ownerElement : node;
                const html = element?.namespaceURI === HTML_NAMESPACE && element.ownerDocument.contentType === 'text/html';
                if (kind === 2) return !node.namespaceURI && node.localName === (html ? lower : name);
                return html ? node.localName === lower : !node.namespaceURI && node.localName === name;
            };
        };
        const filter = (nodes, predicates) => {
            for (const predicate of predicates) {
                const size = nodes.length;
                nodes = nodes.filter((node, index) => {
                    const value = evaluate(predicate, { node, position: index + 1, size });
                    return typeof value === 'number' ? value === index + 1 : boolean(value);
                });
            }
            return nodes;
        };
        const applyStep = (nodes, step) => {
            const matches = step.matches ??= matcher(step.axis, step.test);
            const select = node => filter(axes[step.axis](node).filter(matches), step.predicates);
            if (nodes.length === 1) {
                const found = select(nodes[0]);
                return REVERSED.has(step.axis) ? found.reverse() : found;
            }
            return inDocumentOrder(nodes.flatMap(select));
        };
        const evaluatePath = (tree, context) => {
            let nodes;
            if (tree.start === 'context') nodes = [context.node];
            else if (tree.start === 'root') nodes = [rootOf(context.node)];
            else {
                nodes = evaluate(tree.start, context);
                if (!Array.isArray(nodes)) throw new TypeError('XPath expected a node-set');
                nodes = filter(nodes, tree.predicates);
            }
            for (const step of tree.steps) nodes = applyStep(nodes, step);
            return nodes;
        };
        const evaluateBinary = ({ operator, left, right }, context) => {
            if (operator === 'or') return boolean(evaluate(left, context)) || boolean(evaluate(right, context));
            if (operator === 'and') return boolean(evaluate(left, context)) && boolean(evaluate(right, context));
            const values = [evaluate(left, context), evaluate(right, context)];
            const apply = arithmetic[operator];
            return apply ? apply(number(values[0]), number(values[1])) : compare(operator, ...values);
        };
        const evaluate = (tree, context) => {
            switch (tree.kind) {
                case 'constant': return tree.value;
                case 'path': return evaluatePath(tree, context);
                case 'binary': return evaluateBinary(tree, context);
                case 'negate': {
                    const value = number(evaluate(tree.value, context));
                    return tree.odd ? -value : value;
                }
                case 'union': {
                    const sets = tree.parts.map(part => evaluate(part, context));
                    if (!sets.every(Array.isArray)) throw new TypeError('XPath expected a node-set');
                    return inDocumentOrder(sets.flat());
                }
                default: return xpathFunctions[tree.name][2](context, tree.args.map(argument => evaluate(argument, context)));
            }
        };

        const token = {}, results = new WeakMap(), expressions = new WeakMap();
        const ITERATORS = [4, 5], SNAPSHOTS = [6, 7], SINGLES = [8, 9];
        const constants = { ANY_TYPE: 0, NUMBER_TYPE: 1, STRING_TYPE: 2, BOOLEAN_TYPE: 3,
            UNORDERED_NODE_ITERATOR_TYPE: 4, ORDERED_NODE_ITERATOR_TYPE: 5,
            UNORDERED_NODE_SNAPSHOT_TYPE: 6, ORDERED_NODE_SNAPSHOT_TYPE: 7,
            ANY_UNORDERED_NODE_TYPE: 8, FIRST_ORDERED_NODE_TYPE: 9 };
        const versionOf = root => host('treeVersion', nodeId(root));
        const valueOf = (result, types) => {
            const state = results.get(result);
            if (!types.includes(state.type)) throw new TypeError('The XPathResult has another type');
            return state;
        };
        class XPathResult {
            constructor(key, value, type, context) {
                if (key !== token) throw new TypeError('Illegal constructor');
                if (type === 0) type = Array.isArray(value) ? 4
                    : { number: 1, string: 2, boolean: 3 }[typeof value];
                if (type >= 4 && !Array.isArray(value)) throw new TypeError('The XPath result is not a node-set');
                const root = rootOf(context);
                const convert = { 1: number, 2: string, 3: boolean }[type];
                results.set(this, { type, value: convert ? convert(value) : value, index: 0,
                    root, version: ITERATORS.includes(type) ? versionOf(root) : 0 });
            }
            get resultType() { return results.get(this).type; }
            get numberValue() { return valueOf(this, [1]).value; }
            get stringValue() { return valueOf(this, [2]).value; }
            get booleanValue() { return valueOf(this, [3]).value; }
            get singleNodeValue() { return valueOf(this, SINGLES).value[0] ?? null; }
            get invalidIteratorState() {
                const state = results.get(this);
                return ITERATORS.includes(state.type) && state.version !== versionOf(state.root);
            }
            get snapshotLength() { return valueOf(this, SNAPSHOTS).value.length; }
            iterateNext() {
                const state = valueOf(this, ITERATORS);
                if (this.invalidIteratorState)
                    throw new DOMException('The document changed during the iteration', 'InvalidStateError');
                return state.value[state.index++] ?? null;
            }
            snapshotItem(index) { return valueOf(this, SNAPSHOTS).value[index >>> 0] ?? null; }
        }
        const run = (tree, context, type) => {
            if (!isNode(context)) throw new TypeError('XPath needs a context node');
            if (![1, 2, 3, 4, 7, 8, 9].includes(context.nodeType) || (isAttribute(context) && !context.ownerElement))
                throw new DOMException('XPath does not support this context node', 'NotSupportedError');
            type = Number(type) & 0xffff;
            if (type > 9) throw new DOMException('Unknown XPathResult type', 'NotSupportedError');
            return new XPathResult(token, evaluate(tree, { node: context, position: 1, size: 1 }), type, context);
        };
        const compile = (expression, resolver) => {
            const tree = parseXPath(String(expression));
            prepare(tree, prefix => {
                if (prefix === 'xml') return 'http://www.w3.org/XML/1998/namespace';
                if (typeof resolver === 'function') return resolver(prefix);
                return resolver?.lookupNamespaceURI(prefix);
            });
            return tree;
        };
        class XPathExpression {
            constructor(key, tree) {
                if (key !== token) throw new TypeError('Illegal constructor');
                expressions.set(this, tree);
            }
            evaluate(contextNode, type = 0, result = null) { return run(expressions.get(this), contextNode, type); }
        }
        class XPathEvaluator {
            createExpression(expression, resolver = null) {
                return new XPathExpression(token, compile(expression, resolver));
            }
            createNSResolver(nodeResolver) { return nodeResolver; }
            evaluate(expression, contextNode, resolver = null, type = 0, result = null) {
                return run(compile(expression, resolver), contextNode, type);
            }
        }
        for (const [name, value] of Object.entries(constants)) for (const target of [XPathResult, XPathResult.prototype])
            Object.defineProperty(target, name, { value, enumerable: true });
        for (const name of ['createExpression', 'createNSResolver', 'evaluate'])
            Object.defineProperty(Document.prototype, name, { value: XPathEvaluator.prototype[name],
                writable: true, enumerable: true, configurable: true });
        for (const type of [XPathResult, XPathExpression, XPathEvaluator]) Object.defineProperty(globalThis, type.name,
            { value: type, writable: true, enumerable: false, configurable: true });
    }
