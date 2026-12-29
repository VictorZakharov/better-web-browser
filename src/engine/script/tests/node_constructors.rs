//! Interfaces that libraries construct or take methods from directly.

use super::*;

fn result(script: &str) -> String {
    let (dom, outcome) = execute_html(&format!(
        "<!doctype html><body><output></output><script>
        const show = (...values) => document.querySelector('output').textContent = values.join('|');
        {script}</script></body>"
    ));
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    dom.elements_named("output").next().unwrap().text_content()
}

#[test]
fn pages_can_construct_text_comments_and_fragments() {
    assert_eq!(
        result(
            "const fragment = new DocumentFragment(), text = new Text('5'), comment = new Comment('c');
            fragment.append(text, comment, new Text());
            const host = document.createElement('p');
            const kinds = [fragment.nodeType, text.nodeType, comment.nodeType, fragment.childNodes.length];
            host.append(fragment);
            show(...kinds, host.innerHTML, host.firstChild === text, text.ownerDocument === document,
                fragment.childNodes.length, text.cloneNode() instanceof Text, text.data);"
        ),
        "11|3|8|3|5<!--c-->|true|true|0|true|5"
    );
}

#[test]
fn pages_can_extend_a_fragment_but_not_bind_an_existing_node() {
    assert_eq!(
        result(
            "class Part extends DocumentFragment { size() { return this.childNodes.length; } }
            const part = new Part(); part.append('a', 'b');
            const forged = new Text(1, 3, '#text', null, null, {});
            show(part.size(), part instanceof Part, forged.data, forged.parentNode);"
        ),
        "2|true|1|"
    );
}

#[test]
fn tag_names_of_xml_documents_match_exactly_and_can_have_a_prefix() {
    assert_eq!(
        result(
            "const xml = new DOMParser().parseFromString(
                '<MPD xmlns=\"urn:mpd\" xmlns:c=\"urn:c\"><BaseURL>x</BaseURL><c:pssh/></MPD>', 'application/xml');
            const count = (root, name) => root.getElementsByTagName(name).length;
            show(count(xml, 'MPD'), count(xml, 'mpd'), count(xml.documentElement, 'BaseURL'),
                count(xml, 'c:pssh'), count(xml, 'pssh'), count(xml, '*'),
                count(document, 'OUTPUT'), count(document, 'output'), count(document, 'a,output'));"
        ),
        "1|0|1|1|0|3|1|1|0"
    );
}

#[test]
fn history_methods_are_on_its_interface() {
    assert_eq!(
        result(
            "const { replaceState } = History.prototype;
            replaceState.call(history, { page: 2 }, '');
            let refused; try { new History(); } catch (error) { refused = error.name; }
            show(history instanceof History, history.state.page, refused, String(history),
                Object.hasOwn(history, 'pushState'));"
        ),
        "true|2|TypeError|[object History]|false"
    );
}

#[test]
fn a_caption_can_last_until_the_media_ends() {
    assert_eq!(
        result(
            "const cue = new VTTCue(1, Infinity, 'text');
            const track = document.createElement('video').addTextTrack('captions'); track.addCue(cue);
            const refused = end => { try { new VTTCue(1, end, ''); } catch (error) { return error.name; } };
            show(track.cues[0].endTime, refused(NaN), refused(-Infinity));"
        ),
        "Infinity|TypeError|TypeError"
    );
}

#[test]
fn a_page_can_have_more_than_a_hundred_scripts() {
    let scripts = "<script>window.ran = (window.ran || 0) + 1;</script>".repeat(150);
    let mut page = crate::engine::page::Page::parse_scripted(
        &format!(
            "<!doctype html><body><output></output>{scripts}\
             <script>document.querySelector('output').textContent = ran;</script></body>"
        ),
        "https://example.com/",
    );
    let outcome = page.execute_scripts();
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let output = page.dom.elements_named("output").next().unwrap();
    assert_eq!(output.text_content(), "150");
}
