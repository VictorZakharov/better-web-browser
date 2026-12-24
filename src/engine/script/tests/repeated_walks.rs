//! Script keeps the nodes around a node until its links change; no change may go unseen.
use super::*;

#[test]
fn repeated_walks_see_every_kind_of_tree_change() {
    let dom = crate::engine::dom::parse_with_scripting(
        "<body><main><a></a>text<b></b><i></i></main><aside></aside><script></script></body>",
        true,
    );
    let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
    let outcome = runtime.execute_initial(&[ScriptInput {
        source_url: "https://example.com/#inline".into(),
        code: r#"
        const [main,aside]=[document.querySelector('main'),document.querySelector('aside')];
        const [a,b,i]=['a','b','i'].map(name=>document.querySelector(name));
        const text=a.nextSibling;
        const watched=[main,aside,a,text,b,i];
        const name=node=>node?node.nodeName.toLowerCase():'-';
        // childNodes comes from the native tree each time its child list changes.
        const check=label=>{
            for(let pass=0;pass<2;pass++)for(const node of watched){
                const parent=node.parentNode,list=[...node.childNodes];
                const same=[node.firstChild===(list[0]??null),node.lastChild===(list.at(-1)??null),
                    ...list.map((child,at)=>child.parentNode===node&&
                        child.nextSibling===(list[at+1]??null)&&child.previousSibling===(list[at-1]??null)),
                    parent?[...parent.childNodes].includes(node):node.nextSibling===null&&node.previousSibling===null];
                if(same.includes(false))throw Error(label+' '+name(node)+' '+same);
            }
        };
        const steps={
            nothing(){},
            append(){main.append(document.createElement('u'))},
            moveWithin(){main.insertBefore(i,a)},
            moveAway(){aside.append(b)},
            moveBack(){main.prepend(b)},
            remove(){text.remove()},
            insert(){a.after(text)},
            replace(){a.replaceWith('new')},
            detachedParent(){const box=document.createElement('div');box.append(a,'x')},
            fragment(){const part=document.createDocumentFragment();part.append(a,i);main.append(part)},
            split(){text.data='onetwo';text.splitText(3)},
            normalize(){main.normalize()},
            adopt(){document.implementation.createHTMLDocument('').body.append(b)},
            comeBack(){aside.append(b)},
            innerHTML(){aside.innerHTML='<s></s><q></q>'},
            textContent(){aside.textContent='plain'},
            shadow(){const root=aside.attachShadow({mode:'open'});root.append(i);
                if(i.parentNode!==root||root.firstChild!==i||root.parentNode!==null)throw Error('shadow')},
            clear(){main.replaceChildren()},
        };
        check('start');
        for(const [label,step] of Object.entries(steps)){step();check(label)}
        globalThis.kept=aside;
        kept.lastChild;kept.nextSibling;
        setTimeout(()=>document.body.dataset.result=
            [kept.lastChild.nodeName,kept.nextSibling.nodeName,kept.parentNode.nodeName].join(),60000);
        "#
        .into(),
        node: dom.elements_named("script").next().unwrap(),
        kind: ScriptKind::Classic,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
        finish_lifecycle: false,
    }]);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    // The parser and the browser move nodes too, between two script tasks.
    let body = dom.elements_named("body").next().unwrap();
    let aside = dom.elements_named("aside").next().unwrap();
    let main = dom.elements_named("main").next().unwrap();
    assert!(Node::insert_before(&body, main.clone(), &aside));
    assert!(Node::append_child(&main, aside.clone()));
    let script = dom.elements_named("script").next().unwrap();
    assert!(Node::append_child(&main, script));
    let outcome = runtime.advance_time(std::time::Duration::from_secs(61), 8);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(
        body.attr("data-result").as_deref(),
        Some("#text,SCRIPT,MAIN")
    );
}

#[test]
fn selector_and_identifier_queries_keep_their_answers_and_order() {
    let (dom, outcome) = execute_html(
        r#"<body><main><p class=x id=one></p><p class=x id=two></p></main><output></output><script>
        const main=document.querySelector('main'),two=document.getElementById('two'),said=[];
        said.push(main.querySelector('.x').id,[...main.querySelectorAll('.x')].map(p=>p.id).join('+'),
            main.querySelector('main'),two.matches('main > .x'),two.matches('.y'),
            two.closest('main')===main,two.closest('p')===two,two.closest('table'),
            two.matches(null),two.matches({toString:()=>'#two'}));
        document.querySelector('output').textContent=said.join();
        </script></body>"#,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(
        dom.elements_named("output").next().unwrap().text_content(),
        "one,one+two,,true,false,true,true,,false,true"
    );
}
