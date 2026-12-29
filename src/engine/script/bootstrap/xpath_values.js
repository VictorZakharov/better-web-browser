    // The nodes, values and functions that XPath 1.0 expressions work on.
    const xpathNodes = (() => {
        const ATTRIBUTE = 2;
        const isAttribute = node => node.nodeType === ATTRIBUTE;
        const parentOf = node => isAttribute(node) ? node.ownerElement : node.parentNode;
        const rootOf = node => { for (let up; (up = parentOf(node)); node = up); return node; };
        // The node after `node` in tree order inside `root`; skips its contents when asked to.
        const next = (node, root, skipContents = false) => {
            if (!skipContents && node.firstChild) return node.firstChild;
            for (; node && node !== root; node = node.parentNode) if (node.nextSibling) return node.nextSibling;
            return null;
        };
        const descendants = node => {
            const found = [];
            if (isAttribute(node)) return found;
            for (let at = next(node, node); at; at = next(at, node)) found.push(at);
            return found;
        };
        const chain = (node, step) => {
            const found = [];
            for (let at = step(node); at; at = step(at)) found.push(at);
            return found;
        };
        const ancestors = node => chain(node, parentOf);
        const following = node => {
            const found = [], root = rootOf(node);
            const first = isAttribute(node) ? next(node.ownerElement, root) : next(node, root, true);
            for (let at = first; at; at = next(at, root)) found.push(at);
            return found;
        };
        const preceding = node => {
            const start = isAttribute(node) ? node.ownerElement : node;
            const skipped = new Set(ancestors(start)), found = [], root = rootOf(start);
            for (let at = root; at && at !== start; at = next(at, root)) if (!skipped.has(at)) found.push(at);
            return found.reverse();
        };
        const siblings = (node, step) => isAttribute(node) ? [] : chain(node, step);
        // Every axis lists its nodes in the order that `position()` counts them.
        const axes = {
            self: node => [node],
            child: node => isAttribute(node) ? [] : Array.from(node.childNodes),
            parent: node => { const parent = parentOf(node); return parent ? [parent] : []; },
            attribute: node => node.attributes ? Array.from(node.attributes) : [],
            // DOM has no namespace nodes.
            namespace: () => [],
            descendant: descendants,
            'descendant-or-self': node => [node, ...descendants(node)],
            ancestor: ancestors,
            'ancestor-or-self': node => [node, ...ancestors(node)],
            following, preceding,
            'following-sibling': node => siblings(node, at => at.nextSibling),
            'preceding-sibling': node => siblings(node, at => at.previousSibling)
        };
        const inDocumentOrder = nodes => {
            const unique = [...new Set(nodes)];
            if (unique.length < 2) return unique;
            const rank = new Map(), wanted = new Set(unique.map(node => isAttribute(node) ? node.ownerElement : node));
            const root = rootOf(unique[0]);
            for (let at = root, index = 0; at && wanted.size; at = next(at, root), index++)
                if (wanted.delete(at)) rank.set(at, index);
            const key = node => isAttribute(node)
                ? [rank.get(node.ownerElement), 1 + Array.from(node.ownerElement.attributes).indexOf(node)]
                : [rank.get(node), 0];
            return unique.map(node => [key(node), node])
                .sort(([left], [right]) => left[0] - right[0] || left[1] - right[1]).map(entry => entry[1]);
        };
        return { axes, inDocumentOrder, rootOf, isAttribute };
    })();
    const xpathValues = (() => {
        const stringOf = node => {
            if (node.nodeType !== 9 && node.nodeType !== 1 && node.nodeType !== 11) return node.nodeValue ?? '';
            // Unlike `textContent`, this also covers the text of a document.
            return node.nodeType === 9 ? node.documentElement?.textContent ?? '' : node.textContent;
        };
        const formatNumber = value => {
            if (!Number.isFinite(value)) return String(value);
            const text = String(Object.is(value, -0) ? 0 : value);
            // XPath never writes an exponent.
            if (!text.includes('e')) return text;
            const [number, exponent] = String(Math.abs(value)).split('e');
            const digits = number.replace('.', '');
            const unsigned = exponent > 0 ? digits.padEnd(Number(exponent) + 1, '0')
                : '0.' + '0'.repeat(-exponent - 1) + digits;
            return (value < 0 ? '-' : '') + unsigned;
        };
        const string = value => {
            if (Array.isArray(value)) return value.length ? stringOf(value[0]) : '';
            return typeof value === 'number' ? formatNumber(value) : String(value);
        };
        const number = value => {
            if (typeof value === 'number') return value;
            if (typeof value === 'boolean') return value ? 1 : 0;
            const text = string(value);
            return /^[ \t\r\n]*-?(\d+(\.\d*)?|\.\d+)[ \t\r\n]*$/.test(text) ? Number(text) : NaN;
        };
        const boolean = value => Array.isArray(value) ? value.length > 0 : Boolean(value);
        const relations = {
            '=': (left, right) => left === right, '!=': (left, right) => left !== right,
            '<': (left, right) => left < right, '<=': (left, right) => left <= right,
            '>': (left, right) => left > right, '>=': (left, right) => left >= right
        };
        // A node-set matches when any of its nodes does (section 3.4).
        const compare = (operator, left, right) => {
            const relation = relations[operator], equality = operator === '=' || operator === '!=';
            if (typeof left === 'boolean' || typeof right === 'boolean') {
                const convert = equality ? boolean : value => number(boolean(value));
                if (equality || Array.isArray(left) || Array.isArray(right))
                    return relation(convert(left), convert(right));
            }
            const lefts = Array.isArray(left) ? left.map(stringOf) : [left];
            const rights = Array.isArray(right) ? right.map(stringOf) : [right];
            const numeric = !equality || typeof left === 'number' || typeof right === 'number';
            const convert = numeric ? number : string;
            const others = rights.map(convert);
            return lefts.some(value => { const one = convert(value); return others.some(other => relation(one, other)); });
        };
        return { string, number, boolean, compare, stringOf };
    })();
    // Each entry has the least and most arguments; `null` stands for any number of them.
    const xpathFunctions = (() => {
        const { string, number, boolean, stringOf } = xpathValues;
        const nodeSet = value => { if (!Array.isArray(value)) throw new TypeError('XPath expected a node-set'); return value; };
        const subject = (context, args) => args.length ? nodeSet(args[0])[0] : context.node;
        const text = (context, args) => args.length ? string(args[0]) : stringOf(context.node);
        const round = value => Number.isFinite(value) ? Math.floor(value + 0.5) : value;
        const words = value => value.split(/[ \t\r\n]+/).filter(Boolean);
        const byId = (context, args) => {
            const value = Array.isArray(args[0]) ? args[0].map(stringOf).join(' ') : string(args[0]);
            const document = context.node.nodeType === 9 ? context.node : context.node.ownerDocument;
            return xpathNodes.inDocumentOrder(words(value).map(id => document.getElementById(id)).filter(Boolean));
        };
        const language = (context, args) => {
            const wanted = string(args[0]).toLowerCase();
            for (const node of xpathNodes.axes['ancestor-or-self'](context.node)) {
                const value = node.nodeType === 1 ? node.getAttribute('xml:lang') : null;
                if (value !== null) return value.toLowerCase() === wanted || value.toLowerCase().startsWith(wanted + '-');
            }
            return false;
        };
        const substring = (_, args) => {
            const characters = Array.from(string(args[0])), start = round(number(args[1]));
            const end = args.length > 2 ? start + round(number(args[2])) : Infinity;
            return characters.filter((_, index) => index + 1 >= start && index + 1 < end).join('');
        };
        const translate = (_, args) => {
            const from = Array.from(string(args[1])), to = Array.from(string(args[2]));
            return Array.from(string(args[0]), character => {
                const index = from.indexOf(character);
                return index < 0 ? character : to[index] ?? '';
            }).join('');
        };
        const qualifiedName = node => {
            if (!node) return '';
            if (node.nodeType === 1 || node.nodeType === 2)
                return node.prefix ? `${node.prefix}:${node.localName}` : node.localName;
            return node.nodeType === 7 ? node.target : '';
        };
        return Object.assign(Object.create(null), {
            last: [0, 0, context => context.size],
            position: [0, 0, context => context.position],
            count: [1, 1, (_, args) => nodeSet(args[0]).length],
            id: [1, 1, byId],
            'local-name': [0, 1, (context, args) => {
                const node = subject(context, args);
                return node?.nodeType === 7 ? node.target : node?.localName ?? '';
            }],
            'namespace-uri': [0, 1, (context, args) => subject(context, args)?.namespaceURI ?? ''],
            name: [0, 1, (context, args) => qualifiedName(subject(context, args))],
            string: [0, 1, text],
            concat: [2, null, (_, args) => args.map(string).join('')],
            'starts-with': [2, 2, (_, args) => string(args[0]).startsWith(string(args[1]))],
            contains: [2, 2, (_, args) => string(args[0]).includes(string(args[1]))],
            'substring-before': [2, 2, (_, args) => {
                const value = string(args[0]), index = value.indexOf(string(args[1]));
                return index < 0 ? '' : value.slice(0, index);
            }],
            'substring-after': [2, 2, (_, args) => {
                const value = string(args[0]), mark = string(args[1]), index = value.indexOf(mark);
                return index < 0 ? '' : value.slice(index + mark.length);
            }],
            substring: [2, 3, substring],
            'string-length': [0, 1, (context, args) => Array.from(text(context, args)).length],
            'normalize-space': [0, 1, (context, args) => words(text(context, args)).join(' ')],
            translate: [3, 3, translate],
            boolean: [1, 1, (_, args) => boolean(args[0])],
            not: [1, 1, (_, args) => !boolean(args[0])],
            true: [0, 0, () => true],
            false: [0, 0, () => false],
            lang: [1, 1, language],
            number: [0, 1, (context, args) => number(args.length ? args[0] : stringOf(context.node))],
            sum: [1, 1, (_, args) => nodeSet(args[0]).reduce((sum, node) => sum + number(stringOf(node)), 0)],
            floor: [1, 1, (_, args) => Math.floor(number(args[0]))],
            ceiling: [1, 1, (_, args) => Math.ceil(number(args[0]))],
            round: [1, 1, (_, args) => round(number(args[0]))]
        });
    })();
