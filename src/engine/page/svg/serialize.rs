//! Bounded decoder input, including referenced definitions from sibling SVGs.
use super::references::{Dependencies, IndexCache, References};
use crate::engine::css::{ComputedStyle, StyleSet};
use crate::engine::dom::{ElementData, NodeData, NodeRef};
use crate::limits::{MAX_DOM_NODES, MAX_SVG_SOURCE_BYTES};
use html5ever::Attribute;

#[cfg(test)]
pub(super) fn source(node: &NodeRef, styles: Option<&StyleSet>) -> Result<String, String> {
    source_with_index(node, styles, &mut IndexCache::default()).map(|(source, _)| source)
}

/// The drawing's source, and what it uses outside `node`.
pub(super) fn source_with_index(
    node: &NodeRef,
    styles: Option<&StyleSet>,
    cache: &mut IndexCache,
) -> Result<(String, Option<Dependencies>), String> {
    let references = References::collect_with_index(node, cache)?;
    let mut writer = Writer {
        output: String::new(),
        nodes: 0,
        references: &references,
        host: styles.and_then(|styles| styles.styles.get(&node.id()).map(|style| &**style)),
    };
    writer.node(node, true, styles, 0)?;
    let output = writer.output;
    Ok((output, references.into_dependencies()))
}

/// Whether `child` is the fallback of a `switch` that shows a foreign object instead.
fn is_unused_alternative(node: &NodeRef, child: &NodeRef) -> bool {
    node.tag_name() == Some("switch")
        && child.element().is_some()
        && node
            .children
            .borrow()
            .iter()
            .find(|child| child.element().is_some())
            .is_some_and(|first| first.tag_name() == Some("foreignObject"))
}

struct Writer<'a> {
    output: String,
    nodes: usize,
    references: &'a References,
    /// The style of the drawing. Definitions from elsewhere inherit custom properties from it.
    host: Option<&'a ComputedStyle>,
}

impl Writer<'_> {
    fn push(&mut self, value: &str) -> Result<(), String> {
        if value.len() > MAX_SVG_SOURCE_BYTES.saturating_sub(self.output.len()) {
            return Err("inline SVG exceeds source byte budget".into());
        }
        self.output.push_str(value);
        Ok(())
    }

    fn push_all(&mut self, values: &[&str]) -> Result<(), String> {
        values.iter().try_for_each(|value| self.push(value))
    }

    fn escape(&mut self, value: &str) -> Result<(), String> {
        for character in value.chars() {
            let mut bytes = [0; 4];
            self.push(match character {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                '\'' => "&apos;",
                character => character.encode_utf8(&mut bytes),
            })?;
        }
        Ok(())
    }

    fn node(
        &mut self,
        node: &NodeRef,
        root: bool,
        styles: Option<&StyleSet>,
        depth: usize,
    ) -> Result<(), String> {
        self.nodes += 1;
        if depth > 256 || self.nodes > MAX_DOM_NODES {
            return Err("inline SVG exceeds structural budget".into());
        }
        match &node.data {
            NodeData::Element(element) => self.element(node, element, root, styles, depth),
            NodeData::Text(text) | NodeData::Cdata(text) => self.escape(&text.borrow()),
            _ => Ok(()),
        }
    }

    fn element(
        &mut self,
        node: &NodeRef,
        element: &ElementData,
        root: bool,
        styles: Option<&StyleSet>,
        depth: usize,
    ) -> Result<(), String> {
        let tag = element.name.local.as_ref();
        // Page layout places foreign objects over the drawing (`layout::foreign_object`).
        if tag.eq_ignore_ascii_case("script")
            || tag == "foreignObject"
            || self.references.blocked_uses.contains(&node.id())
        {
            return Ok(());
        }
        let style = styles.and_then(|styles| styles.styles.get(&node.id()));
        self.push_all(&["<", tag])?;
        self.attributes(node, element, root, style.map(|style| &**style))?;
        if let Some(style) = style {
            self.style_attribute(node, tag, root, style)?;
        }
        self.push(">")?;
        self.contents(node, root, styles, depth)?;
        self.push_all(&["</", tag, ">"])
    }

    fn attributes(
        &mut self,
        node: &NodeRef,
        element: &ElementData,
        root: bool,
        style: Option<&ComputedStyle>,
    ) -> Result<(), String> {
        if root {
            self.push(" xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"")?;
        }
        for attribute in element.attrs.borrow().iter() {
            if attribute.value.len() > MAX_SVG_SOURCE_BYTES {
                return Err("inline SVG attribute exceeds source byte budget".into());
            }
            let local = attribute.name.local.as_ref();
            if (style.is_some() && local == "style")
                || (root && declares_namespace(attribute))
                || (local == "id" && !self.references.retain_id(&attribute.value, node.id()))
            {
                continue;
            }
            // The decoder does not know custom properties. `currentColor` stays, because a
            // definition takes it from where it is used.
            match style
                .or(self.host)
                .filter(|_| attribute.value.contains("var("))
            {
                Some(style) => {
                    if let Some(value) = style.resolve_variables(&attribute.value) {
                        self.attribute(attribute, &value)?;
                    }
                }
                None => self.attribute(attribute, &attribute.value)?,
            }
        }
        Ok(())
    }

    fn attribute(&mut self, attribute: &Attribute, value: &str) -> Result<(), String> {
        let local = attribute.name.local.as_ref();
        self.push(" ")?;
        if let Some(prefix) = &attribute.name.prefix {
            self.push_all(&[prefix.as_ref(), ":"])?;
        }
        self.push_all(&[local, "=\""])?;
        if local == "href" {
            self.escape(&super::urls::href(value))?;
        } else if super::urls::is_paint_attribute(local) {
            self.escape(&super::urls::paint(value)?)?;
        } else {
            self.escape(value)?;
        }
        self.push("\"")
    }

    /// The author's own declarations, then the values the document cascade gives the element.
    fn style_attribute(
        &mut self,
        node: &NodeRef,
        tag: &str,
        root: bool,
        style: &ComputedStyle,
    ) -> Result<(), String> {
        self.push(" style=\"")?;
        if let Some(authored) = node.attr("style") {
            self.authored_declarations(&authored, root, style)?;
        }
        let color = style.color;
        self.push(&format!(
            "color:#{:02x}{:02x}{:02x}{:02x}!important",
            color.red, color.green, color.blue, color.alpha
        ))?;
        if root {
            // Root effects, including presentation attributes and
            // SVG-local rules, are composed once by the CSS painter.
            // Preserve attributes for descendant selectors and use
            // a matrix accepted by both CSS and the SVG decoder.
            self.push(";opacity:1!important;transform:matrix(1,0,0,1,0,0)!important")?;
        }
        self.paint_declarations(node, style)?;
        if (root || matches!(tag, "text" | "tspan" | "textPath"))
            && !is_inside(node.parent(), &["defs", "symbol"])
        {
            self.font_declarations(style)?;
        }
        self.push("\"")
    }

    fn paint_declarations(&mut self, node: &NodeRef, style: &ComputedStyle) -> Result<(), String> {
        // The document cascade can match ancestors and rules outside
        // this SVG. Preserve instance inheritance in definitions:
        // the isolated backend resolves their use/marker context.
        if is_inside(Some(node.clone()), &["defs", "symbol", "marker"]) {
            return Ok(());
        }
        for (name, paint) in [("fill", &style.svg_fill), ("stroke", &style.svg_stroke)] {
            self.push_all(&[";", name, ":"])?;
            self.escape(&super::urls::paint(&paint.css_text(style.color))?)?;
            self.push("!important")?;
        }
        Ok(())
    }

    fn font_declarations(&mut self, style: &ComputedStyle) -> Result<(), String> {
        self.push(";font-family:")?;
        self.escape(&style.font_family)?;
        self.push(&format!("!important;font-size:{}px!important;font-weight:{}!important;font-style:{}!important;letter-spacing:{}px!important;word-spacing:{}px!important", style.font_size, style.font_weight, if style.italic { "italic" } else { "normal" }, style.letter_spacing, style.word_spacing))
    }

    fn authored_declarations(
        &mut self,
        authored: &str,
        root: bool,
        style: &ComputedStyle,
    ) -> Result<(), String> {
        // The outer CSS box paints these effects exactly once.
        // Keep its SVG raster local and reusable while transforms,
        // opacity and inset wipes change from frame to frame.
        let filtered;
        let authored = if root {
            let mut excluded = vec![
                "opacity",
                "transform",
                "translate",
                "rotate",
                "scale",
                "transform-origin",
                "transform-box",
            ];
            // URL clips/masks still belong to the SVG decoder;
            // native CSS clipping currently owns inset shapes.
            if !style.clip_path.is_none() {
                excluded.push("clip-path");
            }
            filtered =
                crate::engine::css::cssom::declarations::without_properties(authored, &excluded);
            filtered.as_str()
        } else {
            authored
        };
        let authored = authored.trim_end_matches([';', ' ', '\t', '\r', '\n', '\u{c}']);
        if !authored.is_empty() {
            self.escape(&super::urls::paint(authored)?)?;
            self.push(";")?;
        }
        Ok(())
    }

    fn contents(
        &mut self,
        node: &NodeRef,
        root: bool,
        styles: Option<&StyleSet>,
        depth: usize,
    ) -> Result<(), String> {
        if root && !self.references.targets.is_empty() {
            self.push("<defs>")?;
            // Do not freeze inherited currentColor from the original definition's
            // parent: use instances inherit from their referencing element.
            for target in &self.references.targets {
                self.node(target, false, None, depth + 1)?;
            }
            self.push("</defs>")?;
        }
        for child in node.children.borrow().iter() {
            if is_unused_alternative(node, child) {
                continue;
            }
            self.node(child, false, styles, depth + 1)?;
        }
        Ok(())
    }
}

/// Whether an attribute declares a namespace, which the serialized root already does.
fn declares_namespace(attribute: &Attribute) -> bool {
    attribute.name.local.as_ref() == "xmlns"
        || attribute
            .name
            .prefix
            .as_ref()
            .is_some_and(|prefix| prefix.as_ref() == "xmlns")
}

fn is_inside(node: Option<NodeRef>, tags: &[&str]) -> bool {
    std::iter::successors(node, |node| node.parent())
        .any(|node| node.tag_name().is_some_and(|tag| tags.contains(&tag)))
}
