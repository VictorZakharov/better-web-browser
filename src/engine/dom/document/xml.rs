//! Bounded, namespace-aware XML document construction. No external entities are fetched.
use super::super::{Node, NodeData, NodeRef};
use crate::limits::{MAX_DOM_DEPTH, MAX_DOM_NODES, MAX_HTML_INPUT_BYTES};
use ::xml::attribute::OwnedAttribute;
use ::xml::common::Position;
use ::xml::name::OwnedName;
use ::xml::namespace::Namespace;
use ::xml::reader::{ParserConfig, XmlEvent};
use html5ever::{Attribute, QualName};
use std::cell::RefCell;
use std::rc::Rc;
pub(crate) mod encoding;
mod namespaces;

pub(crate) fn error_document(error: &str) -> NodeRef {
    let document = Node::create_document();
    replace_with_error(&document, error);
    document
}

/// Replaces a document's partial tree with the parser-error tree browsers expose
/// for a well-formedness violation (the Gecko parsererror namespace, as DOMParser uses).
pub(crate) fn replace_with_error(document: &NodeRef, error: &str) {
    let children: Vec<_> = document.children.borrow().iter().cloned().collect();
    for child in children {
        Node::remove_child(document, &child);
    }
    let root = Node::create_element_ns_for(
        document,
        "http://www.mozilla.org/newlayout/xml/parsererror.xml",
        "parsererror",
    );
    Node::append_child(&root, Node::create_text_for(document, error));
    Node::append_child(document, root);
}

pub(crate) fn parse(input: &str) -> Result<NodeRef, String> {
    let document = Node::create_document();
    parse_into(&document, input)?;
    Ok(document)
}

/// Builds `input` into the empty `document`. On error the partial tree is left in place.
pub(crate) fn parse_into(document: &NodeRef, input: &str) -> Result<(), String> {
    // DOMParser receives an already-decoded string. Force UTF-8, but consume its
    // optional leading BOM before the reader's encoding override disables sniffing.
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut reader = ParserConfig::new()
        .ignore_comments(false)
        .allow_multiple_root_elements(false)
        .ignore_root_level_whitespace(true)
        .override_encoding(Some(::xml::Encoding::Utf8))
        .ignore_invalid_encoding_declarations(true)
        .max_entity_expansion_length(MAX_HTML_INPUT_BYTES)
        .max_entity_expansion_depth(16)
        .max_data_length(MAX_HTML_INPUT_BYTES)
        .create_reader(input.as_bytes());
    let mut declarations = namespaces::Declarations::new(input);
    let mut tree = TreeBuilder::new(document);
    let mut expanded_bytes = 0usize;
    loop {
        let event = reader.next().map_err(|error| error.to_string())?;
        expanded_bytes = expanded_bytes.saturating_add(expanded_length(&event));
        if expanded_bytes > MAX_HTML_INPUT_BYTES {
            return Err("XML expanded text limit exceeded".into());
        }
        match event {
            XmlEvent::StartDocument { .. } => {}
            XmlEvent::EndDocument => return Ok(()),
            XmlEvent::StartElement {
                name,
                attributes,
                namespace,
            } => {
                let declared = declarations.at(reader.position());
                tree.open(name, attributes, namespace, declared)?;
            }
            XmlEvent::EndElement { .. } => tree.close(),
            XmlEvent::Doctype { .. } => {
                let ids = reader.doctype_ids().ok_or("Missing doctype identifiers")?;
                tree.append(Node::create_doctype_for(
                    document,
                    ids.name(),
                    ids.public_id().unwrap_or_default(),
                    ids.system_id().unwrap_or_default(),
                ))?;
            }
            event => {
                if let Some(node) = character_data(document, event) {
                    tree.append(node)?;
                }
            }
        }
    }
}

/// The text an event adds to the document, after entity expansion.
fn expanded_length(event: &XmlEvent) -> usize {
    match event {
        XmlEvent::Characters(text)
        | XmlEvent::Whitespace(text)
        | XmlEvent::CData(text)
        | XmlEvent::Comment(text) => text.len(),
        XmlEvent::StartElement { attributes, .. } => {
            attributes.iter().map(|attr| attr.value.len()).sum()
        }
        _ => 0,
    }
}

/// The text, comment or processing instruction that an event stands for.
fn character_data(document: &NodeRef, event: XmlEvent) -> Option<NodeRef> {
    let data = match event {
        XmlEvent::Characters(text) | XmlEvent::Whitespace(text) => {
            return Some(Node::create_text_for(document, &text));
        }
        XmlEvent::Comment(text) => return Some(Node::create_comment_for(document, &text)),
        XmlEvent::CData(text) => NodeData::Cdata(RefCell::new(text)),
        XmlEvent::ProcessingInstruction { name, data } => NodeData::ProcessingInstruction {
            target: name,
            contents: RefCell::new(data.unwrap_or_default()),
        },
        _ => return None,
    };
    Some(Node::new_in(Rc::clone(&document.identity), data))
}

/// The open elements of the document being built, with the namespaces in scope in each.
struct TreeBuilder<'a> {
    document: &'a NodeRef,
    stack: Vec<NodeRef>,
    namespaces: Vec<Namespace>,
    count: usize,
}

impl<'a> TreeBuilder<'a> {
    fn new(document: &'a NodeRef) -> Self {
        Self {
            document,
            stack: vec![document.clone()],
            namespaces: vec![Namespace::empty()],
            count: 1,
        }
    }

    /// Opens an element. `declared` lists the namespace prefixes its tag declares, when the
    /// source shows them; otherwise they follow from the namespaces that changed.
    fn open(
        &mut self,
        name: OwnedName,
        attributes: Vec<OwnedAttribute>,
        namespace: Namespace,
        declared: Option<Vec<String>>,
    ) -> Result<(), String> {
        if self.stack.len() >= MAX_DOM_DEPTH {
            return Err("XML depth limit exceeded".into());
        }
        let qualified = name.prefix.as_ref().map_or_else(
            || name.local_name.clone(),
            |prefix| format!("{prefix}:{}", name.local_name),
        );
        let node = Node::create_element_ns_for(
            self.document,
            name.namespace.as_deref().unwrap_or_default(),
            &qualified,
        );
        let mut attrs = expanded_attributes(attributes)?;
        let declared = declared.unwrap_or_else(|| self.changed_prefixes(&namespace));
        attrs.extend(declared.iter().map(|prefix| {
            let uri = namespace.get(prefix).unwrap_or_default();
            namespace_declaration(prefix, uri)
        }));
        let element = node.element().unwrap();
        *element.attrs_mut() = attrs;
        // XML-parser-created script elements are parser-inserted.
        // https://html.spec.whatwg.org/multipage/xhtml.html#parsing-xhtml-documents
        element.script_parser_inserted.set(true);
        Node::append_child(self.stack.last().unwrap(), node.clone());
        self.stack.push(node);
        self.namespaces.push(namespace);
        self.count_node()
    }

    fn close(&mut self) {
        self.stack.pop();
        self.namespaces.pop();
    }

    fn append(&mut self, child: NodeRef) -> Result<(), String> {
        self.count_node()?;
        Node::append_child(self.stack.last().unwrap(), child);
        Ok(())
    }

    fn count_node(&mut self) -> Result<(), String> {
        self.count += 1;
        if self.count >= MAX_DOM_NODES {
            return Err("XML node limit exceeded".into());
        }
        Ok(())
    }

    fn changed_prefixes(&self, namespace: &Namespace) -> Vec<String> {
        let outer = self.namespaces.last().unwrap();
        namespace
            .iter()
            .filter(|(prefix, uri)| {
                *prefix != "xml" && *prefix != "xmlns" && outer.get(prefix) != Some(uri)
            })
            .map(|(prefix, _)| prefix.to_string())
            .collect()
    }
}

fn expanded_attributes(attributes: Vec<OwnedAttribute>) -> Result<Vec<Attribute>, String> {
    let mut expanded = std::collections::HashSet::new();
    let mut attrs = Vec::new();
    for attr in attributes {
        if !expanded.insert((attr.name.namespace.clone(), attr.name.local_name.clone())) {
            return Err("Duplicate expanded attribute name".into());
        }
        attrs.push(Attribute {
            name: QualName::new(
                attr.name.prefix.map(Into::into),
                attr.name.namespace.unwrap_or_default().into(),
                attr.name.local_name.into(),
            ),
            value: attr.value.into(),
        });
    }
    Ok(attrs)
}

fn namespace_declaration(prefix: &str, uri: &str) -> Attribute {
    Attribute {
        name: QualName::new(
            (!prefix.is_empty()).then(|| "xmlns".into()),
            "http://www.w3.org/2000/xmlns/".into(),
            if prefix.is_empty() { "xmlns" } else { prefix }.into(),
        ),
        value: uri.into(),
    }
}
