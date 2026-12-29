    // XPath 1.0 expressions as syntax trees. https://www.w3.org/TR/1999/REC-xpath-19991116/
    const parseXPath = (() => {
        const AXES = new Set(['ancestor', 'ancestor-or-self', 'attribute', 'child', 'descendant',
            'descendant-or-self', 'following', 'following-sibling', 'namespace', 'parent',
            'preceding', 'preceding-sibling', 'self']);
        const NODE_TYPES = new Set(['comment', 'text', 'processing-instruction', 'node']);
        const NAME = '[\\p{L}_][\\p{L}\\p{N}\\p{M}_.\\-\\u00B7]*';
        const TOKEN = new RegExp(`\\s*(?:(\\d+(?:\\.\\d*)?|\\.\\d+)|("[^"]*"|'[^']*')`
            + `|(\\$${NAME}(?::${NAME})?)|(${NAME}:\\*|${NAME}(?::(?!:)${NAME})?)`
            + `|(::|\\.\\.|//|!=|<=|>=|[()[\\].@,/|+\\-=<>*]))`, 'uy');
        const WORD_OPERATORS = new Set(['and', 'or', 'mod', 'div']);
        const invalid = expression => new DOMException(
            `'${expression}' is not a valid XPath expression`, 'SyntaxError');
        const tokenize = expression => {
            const tokens = [];
            TOKEN.lastIndex = 0;
            while (/\S/.test(expression.slice(TOKEN.lastIndex))) {
                const match = TOKEN.exec(expression);
                if (!match) throw invalid(expression);
                const [, number, literal, variable, name, symbol] = match;
                const before = tokens[tokens.length - 1];
                // After an operand, `*` multiplies and these names are operators (section 3.7).
                const afterOperand = before && !before.operator
                    && !['@', '::', '(', '[', ','].includes(before.symbol);
                if (number !== undefined) tokens.push({ number: Number(number) });
                else if (literal !== undefined) tokens.push({ literal: literal.slice(1, -1) });
                else if (variable !== undefined) tokens.push({ variable: variable.slice(1) });
                else if (name !== undefined) {
                    if (afterOperand && WORD_OPERATORS.has(name)) tokens.push({ symbol: name, operator: true });
                    else tokens.push({ name });
                } else {
                    const operator = symbol === '*' ? afterOperand
                        : ['/', '//', '|', '+', '-', '=', '!=', '<', '<=', '>', '>='].includes(symbol);
                    tokens.push(symbol === '*' && !operator ? { name: '*' } : { symbol, operator });
                }
            }
            return tokens;
        };
        // From the loosest to the tightest binding.
        const BINARY = [['or'], ['and'], ['=', '!='], ['<', '<=', '>', '>='], ['+', '-'], ['*', 'div', 'mod']];
        const ANY_DESCENDANT = { axis: 'descendant-or-self', test: { type: 'node' }, predicates: [] };
        class Parser {
            constructor(expression) {
                this.expression = expression;
                this.tokens = tokenize(expression);
                this.index = 0;
                this.depth = 0;
            }
            fail() { throw invalid(this.expression); }
            peek(offset = 0) { return this.tokens[this.index + offset] ?? {}; }
            take(symbol) {
                if (this.peek().symbol !== symbol) return false;
                this.index++;
                return true;
            }
            expect(symbol) { if (!this.take(symbol)) this.fail(); }
            parse() {
                const tree = this.binary(0);
                if (this.index !== this.tokens.length) this.fail();
                return tree;
            }
            binary(level) {
                if (level === BINARY.length) return this.unary();
                // Each level of nesting uses native stack here and again in the evaluation.
                if (level === 0 && ++this.depth > 200) this.fail();
                let left = this.binary(level + 1);
                while (BINARY[level].includes(this.peek().symbol)) {
                    const operator = this.tokens[this.index++].symbol;
                    left = { kind: 'binary', operator, left, right: this.binary(level + 1) };
                }
                if (level === 0) this.depth--;
                return left;
            }
            unary() {
                let negations = 0;
                while (this.take('-')) negations++;
                const value = this.union();
                return negations ? { kind: 'negate', odd: negations % 2 === 1, value } : value;
            }
            union() {
                const parts = [this.path()];
                while (this.take('|')) parts.push(this.path());
                return parts.length === 1 ? parts[0] : { kind: 'union', parts };
            }
            startsFilter() {
                const token = this.peek();
                return token.number !== undefined || token.literal !== undefined
                    || token.variable !== undefined || token.symbol === '('
                    || (token.name !== undefined && this.peek(1).symbol === '(' && !NODE_TYPES.has(token.name));
            }
            path() {
                if (this.startsFilter()) {
                    const primary = this.primary();
                    const predicates = this.predicates();
                    const steps = ['/', '//'].includes(this.peek().symbol) ? this.steps() : [];
                    return predicates.length || steps.length
                        ? { kind: 'path', start: primary, predicates, steps } : primary;
                }
                if (this.peek().symbol === '/' && !this.startsStep(1)) {
                    this.index++;
                    return { kind: 'path', start: 'root', predicates: [], steps: [] };
                }
                const start = ['/', '//'].includes(this.peek().symbol) ? 'root' : 'context';
                return { kind: 'path', start, predicates: [], steps: this.steps(start === 'context') };
            }
            startsStep(offset) {
                const token = this.peek(offset);
                return token.name !== undefined || ['.', '..', '@'].includes(token.symbol);
            }
            steps(relative = false) {
                const steps = relative ? [this.step()] : [];
                for (;;) {
                    if (this.take('//')) steps.push(ANY_DESCENDANT);
                    else if (!this.take('/')) return steps;
                    steps.push(this.step());
                }
            }
            step() {
                if (this.take('.')) return { axis: 'self', test: { type: 'node' }, predicates: [] };
                if (this.take('..')) return { axis: 'parent', test: { type: 'node' }, predicates: [] };
                let axis = 'child';
                if (this.take('@')) axis = 'attribute';
                else if (this.peek(1).symbol === '::') {
                    axis = this.peek().name;
                    if (!AXES.has(axis)) this.fail();
                    this.index += 2;
                }
                return { axis, test: this.nodeTest(), predicates: this.predicates() };
            }
            nodeTest() {
                const { name } = this.peek();
                if (name === undefined) this.fail();
                this.index++;
                if (NODE_TYPES.has(name) && this.take('(')) {
                    const test = { type: name };
                    if (name === 'processing-instruction' && this.peek().literal !== undefined)
                        test.target = this.tokens[this.index++].literal;
                    this.expect(')');
                    return test;
                }
                const colon = name.indexOf(':');
                return colon < 0 ? { name } : { prefix: name.slice(0, colon), name: name.slice(colon + 1) };
            }
            predicates() {
                const predicates = [];
                while (this.take('[')) {
                    predicates.push(this.binary(0));
                    this.expect(']');
                }
                return predicates;
            }
            primary() {
                const token = this.tokens[this.index++];
                if (token.number !== undefined) return { kind: 'constant', value: token.number };
                if (token.literal !== undefined) return { kind: 'constant', value: token.literal };
                // The DOM interfaces have no way to bind a variable.
                if (token.variable !== undefined) this.fail();
                if (token.symbol === '(') {
                    const value = this.binary(0);
                    this.expect(')');
                    return value;
                }
                this.expect('(');
                const args = [];
                if (!this.take(')')) {
                    do args.push(this.binary(0)); while (this.take(','));
                    this.expect(')');
                }
                return { kind: 'call', name: token.name, args };
            }
        }
        return expression => new Parser(expression).parse();
    })();
