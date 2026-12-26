//! XML serialization with namespace fixup for live DOM trees.
//!
//! A prefix is only emitted when it is bound to the node's namespace in that
//! element's scope. Attributes cannot use a default namespace, so unprefixed
//! namespaced attributes receive a stable generated prefix.

use super::super::*;
use std::collections::{HashMap, HashSet};

const HTML_NS: &str = "http://www.w3.org/1999/xhtml";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

#[derive(Clone)]
struct Namespaces {
    default: String,
    prefixes: HashMap<String, String>,
    next: usize,
}

impl Default for Namespaces {
    fn default() -> Self {
        Self {
            default: String::new(),
            prefixes: HashMap::from([("xml".into(), XML_NS.into())]),
            next: 1,
        }
    }
}

impl Namespaces {
    fn generated_prefix(&mut self) -> String {
        loop {
            let prefix = format!("ns{}", self.next);
            self.next += 1;
            if !self.prefixes.contains_key(&prefix) {
                return prefix;
            }
        }
    }

    fn prefix_for(&self, namespace: &str) -> Option<&str> {
        self.prefixes
            .iter()
            .filter(|(prefix, value)| prefix.as_str() != "xmlns" && value.as_str() == namespace)
            .map(|(prefix, _)| prefix.as_str())
            .min()
    }
}

pub(in crate::engine::script) fn serialize_xml_node(node: &NodeRef) -> String {
    let mut result = String::new();
    append_node(node, &Namespaces::default(), &mut result);
    result
}

fn append_node(node: &NodeRef, inherited: &Namespaces, output: &mut String) {
    match &node.data {
        NodeData::Element(element) => append_element(node, element, inherited, output),
        NodeData::Text(text) => escape_text(&text.borrow(), output),
        NodeData::Cdata(text) => {
            output.push_str("<![CDATA[");
            output.push_str(&text.borrow().replace("]]>", "]]]]><![CDATA[>"));
            output.push_str("]]>");
        }
        NodeData::Comment(comment) => {
            output.push_str("<!--");
            output.push_str(&comment.borrow());
            output.push_str("-->");
        }
        NodeData::ProcessingInstruction { target, contents } => {
            output.push_str("<?");
            output.push_str(target);
            let contents = contents.borrow();
            if !contents.is_empty() {
                output.push(' ');
                output.push_str(&contents);
            }
            output.push_str("?>");
        }
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => {
            output.push_str("<!DOCTYPE ");
            output.push_str(name);
            if !public_id.is_empty() {
                output.push_str(" PUBLIC \"");
                output.push_str(public_id);
                output.push_str("\" \"");
                output.push_str(system_id);
                output.push('"');
            } else if !system_id.is_empty() {
                output.push_str(" SYSTEM \"");
                output.push_str(system_id);
                output.push('"');
            }
            output.push('>');
        }
        NodeData::Document | NodeData::ShadowRoot(_) => {
            for child in node.children.borrow().iter() {
                append_node(child, inherited, output);
            }
        }
    }
}

fn append_element(
    node: &NodeRef,
    element: &crate::engine::dom::ElementData,
    inherited: &Namespaces,
    output: &mut String,
) {
    let mut scope = ElementScope {
        namespaces: inherited.clone(),
        declarations: Vec::new(),
        declared_here: HashSet::new(),
    };
    let attributes = element.attrs.borrow();
    // Apply explicit namespace declarations before choosing the element's name.
    for attribute in attributes
        .iter()
        .filter(|attr| attr.name.ns.as_ref() == XMLNS_NS)
    {
        scope.read_declaration(attribute.name.local.as_ref(), attribute.value.to_string());
    }
    let namespace = element.name.ns.as_ref();
    let prefix = scope.element_prefix(&element.name);
    let mut serialized_attributes = Vec::new();
    for attribute in attributes
        .iter()
        .filter(|attr| attr.name.ns.as_ref() != XMLNS_NS)
    {
        let qualified = scope.attribute_name(&attribute.name);
        serialized_attributes.push((qualified, attribute.value.to_string()));
    }

    output.push('<');
    append_name(prefix.as_deref(), &element.name.local, output);
    for (name, value) in scope.declarations.into_iter().chain(serialized_attributes) {
        output.push(' ');
        output.push_str(&name);
        output.push_str("=\"");
        escape_attribute(&value, output);
        output.push('"');
    }
    let target = element
        .template_contents
        .borrow()
        .clone()
        .unwrap_or_else(|| node.clone());
    if target.children.borrow().is_empty()
        && let Some(end) = empty_element_end(namespace, &element.name.local)
    {
        output.push_str(end);
        return;
    }
    output.push('>');
    for child in target.children.borrow().iter() {
        append_node(child, &scope.namespaces, output);
    }
    output.push_str("</");
    append_name(prefix.as_deref(), &element.name.local, output);
    output.push('>');
}

fn append_name(prefix: Option<&str>, local_name: &str, output: &mut String) {
    if let Some(prefix) = prefix {
        output.push_str(prefix);
        output.push(':');
    }
    output.push_str(local_name);
}

/// How the start tag of an element without children ends when it has no end tag.
fn empty_element_end(namespace: &str, local_name: &str) -> Option<&'static str> {
    if namespace != HTML_NS {
        return Some("/>");
    }
    // DOM Parsing §5.2.1.1: non-void HTML elements need both tags even in
    // XML serialization, so reparsing as HTML does not swallow siblings.
    is_html_void(local_name).then_some(" />")
}

/// The namespaces in scope at one element, and the declarations that its start tag needs.
struct ElementScope {
    namespaces: Namespaces,
    declarations: Vec<(String, String)>,
    /// The prefixes that the element's own attributes declare.
    declared_here: HashSet<String>,
}

impl ElementScope {
    fn read_declaration(&mut self, local: &str, value: String) {
        if local == "xmlns" {
            self.namespaces.default.clone_from(&value);
            self.declarations.push(("xmlns".into(), value));
            self.declared_here.insert(String::new());
        } else {
            self.namespaces
                .prefixes
                .insert(local.to_string(), value.clone());
            self.declarations.push((format!("xmlns:{local}"), value));
            self.declared_here.insert(local.to_string());
        }
    }

    fn is_bound(&self, prefix: &str, namespace: &str) -> bool {
        self.namespaces
            .prefixes
            .get(prefix)
            .is_some_and(|uri| uri == namespace)
    }

    fn declare(&mut self, prefix: &str, namespace: &str) {
        self.namespaces
            .prefixes
            .insert(prefix.to_string(), namespace.to_string());
        self.declarations
            .push((format!("xmlns:{prefix}"), namespace.to_string()));
    }

    fn declare_generated(&mut self, namespace: &str) -> String {
        let generated = self.namespaces.generated_prefix();
        self.declare(&generated, namespace);
        generated
    }

    fn element_prefix(&mut self, name: &html5ever::QualName) -> Option<String> {
        let namespace = name.ns.as_ref();
        if namespace == XML_NS {
            return Some("xml".to_string());
        }
        if let Some(prefix) = &name.prefix {
            let requested = prefix.as_ref();
            if !self.is_bound(requested, namespace) {
                if self.declared_here.contains(requested) {
                    return Some(self.declare_generated(namespace));
                }
                self.declare(requested, namespace);
            }
            return Some(requested.to_string());
        }
        if self.namespaces.default == namespace {
            return None;
        }
        if self.declared_here.contains("") {
            return Some(self.declare_generated(namespace));
        }
        self.namespaces.default = namespace.to_string();
        self.declarations
            .push(("xmlns".into(), namespace.to_string()));
        None
    }

    fn attribute_name(&mut self, name: &html5ever::QualName) -> String {
        let local = name.local.as_ref();
        match name.ns.as_ref() {
            "" => local.to_string(),
            XML_NS => format!("xml:{local}"),
            namespace => {
                let requested = name.prefix.as_ref().map(|prefix| prefix.as_ref());
                format!("{}:{local}", self.attribute_prefix(requested, namespace))
            }
        }
    }

    fn attribute_prefix(&mut self, requested: Option<&str>, namespace: &str) -> String {
        let bound = requested
            .filter(|prefix| self.is_bound(prefix, namespace))
            .or_else(|| self.namespaces.prefix_for(namespace));
        if let Some(prefix) = bound {
            return prefix.to_string();
        }
        match requested.filter(|prefix| self.is_unused(prefix)) {
            Some(prefix) => {
                self.declare(prefix, namespace);
                prefix.to_string()
            }
            None => self.declare_generated(namespace),
        }
    }

    fn is_unused(&self, prefix: &str) -> bool {
        !self.namespaces.prefixes.contains_key(prefix) && !self.declared_here.contains(prefix)
    }
}

fn is_html_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "basefont"
            | "bgsound"
            | "br"
            | "col"
            | "embed"
            | "frame"
            | "hr"
            | "img"
            | "input"
            | "keygen"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn escape_text(value: &str, output: &mut String) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '\r' => output.push_str("&#xD;"),
            character => output.push(character),
        }
    }
}

fn escape_attribute(value: &str, output: &mut String) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '"' => output.push_str("&quot;"),
            '\t' => output.push_str("&#x9;"),
            '\n' => output.push_str("&#xA;"),
            '\r' => output.push_str("&#xD;"),
            character => output.push(character),
        }
    }
}
