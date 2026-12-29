//! XPath 1.0 through DOM's interfaces. The expected results were checked in Chrome,
//! which differs only in how it writes very large and small numbers and orders a union.
//! https://dom.spec.whatwg.org/#xpath
use super::*;

const BODY: &str = r#"<main lang="en-GB"><i xml:lang="en-GB"></i><ul id="list"><li class="a">1</li><li class="b" hx-on:click="x">2</li><li>3<b>bold</b></li></ul><p id="note">one  two</p><!--remark--><svg><circle r="4"></circle></svg></main>"#;
const HELPERS: &str = r#"const show = value => Array.isArray(value) ? value.map(show).join(' ')
                : value instanceof Attr ? '@' + value.name : value instanceof Element ? value.localName + (value.id && '#' + value.id)
                : value instanceof Node ? value.nodeName + '=' + value.nodeValue : String(value);
            const run = (expression, context = document, type = 0) => {
                try {
                    const result = document.evaluate(expression, context, null, type);
                    if (result.resultType === 1) return result.numberValue;
                    if (result.resultType === 2) return result.stringValue;
                    if (result.resultType === 3) return result.booleanValue;
                    const nodes = [];
                    for (let node; (node = result.iterateNext());) nodes.push(node);
                    return nodes;
                } catch (error) { return error.name; }
            };"#;

/// The text that `script` leaves in the page after [`BODY`].
fn run(script: &str) -> String {
    let (dom, outcome) = execute_html(&format!(
        "<!doctype html><body>{BODY}<output></output><script>{HELPERS}
        document.querySelector('script').remove();
        const output = document.querySelector('output');
        output.remove();
        const text = (() => {{ {script} }})();
        document.body.append(output);
        output.textContent = text;</script></body>"
    ));
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    dom.elements_named("output").next().unwrap().text_content()
}

#[test]
fn expressions_give_the_results_of_other_browsers() {
    let cases = [
        (r#"//li"#, "li li li"),
        (r#"/html/body/main/ul/li[2]/@class"#, "@class"),
        (r#"//LI[@class='b']"#, "li"),
        (
            r#".//*[@*[starts-with(name(), "hx-on:") or starts-with(name(), "hx-on-")]]"#,
            "li",
        ),
        (r#"//li[last()]/b/ancestor::*[1]"#, "li"),
        (r#"//b/ancestor::*[2]"#, "ul#list"),
        (r#"//b/preceding::li"#, "li li"),
        (r#"//ul/following-sibling::*"#, "p#note svg"),
        (r#"//comment()"#, "#comment=remark"),
        (r#"//li[3]/text()"#, "#text=3"),
        (r#"//p | //ul"#, "ul#list p#note"),
        (r#"id('note list')"#, "ul#list p#note"),
        (r#"count(//li) * 2 + 1"#, "7"),
        (r#"7 mod 4 - 2 div 4"#, "2.5"),
        (r#"- - 3"#, "3"),
        (r#"1 div 0"#, "Infinity"),
        (r#"string(0.000000125)"#, "0.000000125"),
        (r#"string(-0.000000125)"#, "-0.000000125"),
        (r#"string(0.0000001)"#, "0.0000001"),
        (
            r#"string(1000000000000000000000000)"#,
            "1000000000000000000000000",
        ),
        (r#"string(//li)"#, "1"),
        (r#"sum(//li[position() < 3])"#, "3"),
        (r#"normalize-space(//p)"#, "one two"),
        (r#"translate('bar', 'abc', 'AB')"#, "BAr"),
        (r#"substring('12345', 1.5, 2.6)"#, "234"),
        (r#"substring('12345', 0, 3)"#, "12"),
        (r#"substring-after('a=b=c', '=')"#, "b=c"),
        (r#"substring-before('a=b=c', '=')"#, "a"),
        (r#"concat('a', 1, true())"#, "a1true"),
        (r#"//li = 2"#, "true"),
        (r#"//li != 2"#, "true"),
        (r#"//li > 3"#, "false"),
        (r#"not(//table)"#, "true"),
        (r#"round(-2.5)"#, "-2"),
        (r#"boolean('false')"#, "true"),
        (r#"//li[lang('en')]"#, ""),
        (r#"//i[lang('en')]"#, "i"),
        (
            r#"local-name(//@*[contains(name(), 'hx-')])"#,
            "hx-on:click",
        ),
        (r#"//circle"#, ""),
        (r#"//*[local-name() = 'circle']/@r"#, "@r"),
        (r#"//ul//text()"#, "#text=1 #text=2 #text=3 #text=bold"),
        (r#"(//li)[2]"#, "li"),
        (r#"//li[2][1]"#, "li"),
        (r#"//*[self::p or self::ul]"#, "ul#list p#note"),
        (r#"/"#, "#document=null"),
        (r#"//li["#, "SyntaxError"),
        (r#"nothing()"#, "SyntaxError"),
        (r#"//x:li"#, "NamespaceError"),
        (r#"1 + "#, "SyntaxError"),
    ];
    let expressions = cases.map(|(expression, _)| expression);
    let list = serde_json::to_string(&expressions[..]).unwrap();
    let results: Vec<String> = serde_json::from_str(&run(&format!(
        "return JSON.stringify({list}.map(expression => show(run(expression))));"
    )))
    .unwrap();
    let wrong = cases
        .iter()
        .zip(&results)
        .filter(|((_, expected), actual)| actual != expected)
        .collect::<Vec<_>>();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn compiled_expressions_and_result_types() {
    assert_eq!(
        run(r#"
        const list = document.getElementById('list');
        const items = new XPathEvaluator().createExpression('li');
        const snapshot = items.evaluate(list, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE);
        const first = items.evaluate(list, XPathResult.FIRST_ORDERED_NODE_TYPE).singleNodeValue;
        const iterator = items.evaluate(list);
        iterator.iterateNext();
        list.append(document.createElement('li'));
        const refused = action => { try { return action(); } catch (error) { return error.name; } };
        const circle = document.evaluate('//s:circle', document,
            prefix => prefix === 's' ? 'http://www.w3.org/2000/svg' : null, 9).singleNodeValue;
        return [snapshot.snapshotLength, snapshot.snapshotItem(2).textContent, snapshot.snapshotItem(3),
            first.textContent, iterator.invalidIteratorState, refused(() => iterator.iterateNext()),
            refused(() => snapshot.numberValue), refused(() => new XPathResult()), circle.localName,
            items.evaluate(list, XPathResult.STRING_TYPE).stringValue,
            refused(() => document.evaluate('1', document, null, 7))].join('|');"#),
        "3|3bold||1|true|InvalidStateError|TypeError|TypeError|circle|1|TypeError"
    );
}

#[test]
fn only_attributes_and_character_data_have_a_node_value() {
    let shown = run("const item = document.querySelector('li');
        document.nodeValue = item.nodeValue = 'ignored';
        return [document.nodeValue, item.nodeValue, document.createDocumentFragment().nodeValue,
            item.firstChild.nodeValue, item.attributes[0].nodeValue].map(String).join('|');");
    assert_eq!(shown, "null|null|null|1|a");
}
