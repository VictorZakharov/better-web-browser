//! SVG presentation attributes are author values, not declaration lists.
//! Resolve after custom properties but before all author sheets (including layers).
//! https://svgwg.org/svg2-draft/styling.html#PresentationAttributes
use super::*;
use cssparser::Token;

pub(super) fn apply(node: &NodeRef, style: &mut ComputedStyle, context: DeclarationContext<'_>) {
    if node.namespace_uri() != Some("http://www.w3.org/2000/svg") {
        return;
    }
    for name in [
        "color",
        "fill",
        "stroke",
        "font-family",
        "font-size",
        "font-weight",
        "font-style",
        "letter-spacing",
        "word-spacing",
        "opacity",
        "display",
        "visibility",
        "transform",
        "transform-origin",
        "width",
        "height",
    ] {
        // Inline SVG roots have CSS layout boxes. Descendant SVG transforms
        // remain owned by the existing SVG rasterizer, not the HTML painter.
        if matches!(name, "transform" | "transform-origin") && node.tag_name() != Some("svg") {
            continue;
        }
        // SVG roots resolve their size attributes with their replaced box; the other shapes
        // are sized by the rasterizer. https://svgwg.org/svg2-draft/geometry.html
        if matches!(name, "width" | "height") && node.tag_name() != Some("foreignObject") {
            continue;
        }
        let Some(value) = node.attr(name) else {
            continue;
        };
        let value = if name == "transform" {
            value
        } else {
            let Some(value) =
                super::super::variables::substitute_variables(&value, &style.custom_properties)
            else {
                continue;
            };
            value
        };
        let Some(value) = value_for_property(name, &value) else {
            continue;
        };
        let declarations = parse_declarations(&format!("{name}:{value}"));
        if declarations.len() != 1 || declarations[0].name != name || declarations[0].important {
            continue;
        }
        super::super::variables::apply_resolved_declaration(
            style,
            &declarations[0],
            DeclarationContext {
                parent: context.parent,
                lower_origin: context.lower_origin,
                layer_start: context.layer_start,
                base_url: context.base_url,
                viewport_width: context.viewport_width,
                viewport_height: context.viewport_height,
            },
        );
    }
}

fn value_for_property(name: &str, value: &str) -> Option<String> {
    if value.len() > crate::limits::MAX_CSS_SOURCE_BYTES {
        return None;
    }
    if name == "transform" {
        return super::super::transform::svg_attribute::css_value(value);
    }
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    while !parser.is_exhausted() {
        match parser.next().ok()? {
            Token::Semicolon | Token::Delim('!') | Token::CurlyBracketBlock => return None,
            _ => {}
        }
    }
    if matches!(
        name,
        "font-size" | "letter-spacing" | "word-spacing" | "width" | "height"
    ) && let Ok(number) = value.trim().parse::<f32>()
    {
        let sized = matches!(name, "font-size" | "width" | "height");
        if !number.is_finite() || (sized && number < 0.0) {
            return None;
        }
        return Some(format!("{number}px"));
    }
    Some(value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(html: &str, id: &str) -> ComputedStyle {
        let dom = crate::engine::dom::parse(html);
        let node = Node::descendants(&dom.document)
            .find(|node| node.attr("id").as_deref() == Some(id))
            .unwrap();
        StyleSet::from_dom(&dom, &[], 800.0).get(&node).clone()
    }

    #[test]
    fn svg_opacity_attributes_have_author_presentation_priority_and_do_not_inherit() {
        let html = "<style>svg.rule{opacity:.8}@layer first{svg.layer{opacity:.6}}</style><svg id=a opacity=.5><g id=g /></svg><svg id=r class=rule opacity=.5></svg><svg id=l class=layer opacity=.5></svg><svg id=bad opacity='.5; color:red'></svg><div id=html opacity=.5></div>";
        for (id, opacity) in [
            ("a", 0.5),
            ("g", 1.0),
            ("r", 0.8),
            ("l", 0.6),
            ("bad", 1.0),
            ("html", 1.0),
        ] {
            assert_eq!(style(html, id).opacity, opacity, "{id}");
        }
    }

    /// Pages hide their icon sheets with `<svg display="none">`, which then takes no space.
    #[test]
    fn svg_display_and_visibility_attributes_enter_the_author_cascade() {
        let html = "<style>.rule{display:block;visibility:visible}</style><svg id=a display=none visibility=hidden></svg><svg id=r class=rule display=none visibility=hidden></svg><svg id=bad display='none; color:red'></svg><div id=html display=none visibility=hidden></div>";
        for (id, hidden, visible) in [
            ("a", true, false),
            ("r", false, true),
            ("bad", false, true),
            ("html", false, true),
        ] {
            let computed = style(html, id);
            assert_eq!(computed.display == Display::None, hidden, "{id}");
            assert_eq!(computed.visibility, visible, "{id}");
        }
    }

    #[test]
    fn svg_root_transform_attributes_enter_the_author_cascade_with_legacy_syntax() {
        let html = "<style>.rule{transform:none}@layer base{.layer{transform:translate(4px,5px)}}</style><svg id=a transform='translate(10 20) scale(2)' transform-origin='0 0'></svg><svg id=r class=rule transform='scale(.5)'></svg><svg id=l class=layer transform='scale(.5)'></svg><svg id=bad transform='scaleX(2)'></svg><svg><g id=g transform='scale(2)' /></svg><div id=html transform='scale(2)'></div>";
        let attribute = style(html, "a");
        assert_eq!(
            attribute
                .transform
                .matrix(100.0, 100.0, 16.0)
                .point(1.0, 1.0),
            (12.0, 22.0)
        );
        assert_eq!(
            attribute.transform_origin.resolve(100.0, 100.0, 16.0),
            (0.0, 0.0)
        );
        assert_eq!(
            style(html, "l")
                .transform
                .matrix(100.0, 100.0, 16.0)
                .point(0.0, 0.0),
            (4.0, 5.0)
        );
        for id in ["r", "bad", "g", "html"] {
            assert!(style(html, id).transform.is_none(), "{id}");
        }
    }

    #[test]
    fn svg_font_attributes_follow_author_cascade_and_rollback_origins() {
        let html = r#"<style>.parent{font-size:30px}.rule{font-size:20px}
            @layer base{.layer{font-size:20px}} .revert{font-size:revert}
            @layer rollback{.rollback{font-size:revert-layer}}</style>
            <div class=parent><svg><text id=attribute font-size=40>A</text>
            <text id=rule class=rule font-size=40>A</text><text id=layer class=layer font-size=40>A</text>
            <text id=revert class=revert font-size=40>A</text><text id=rollback class=rollback font-size=40>A</text></svg></div>"#;
        // Independently captured Chromium 154 values in presentation-fonts.html.
        for (id, size) in [
            ("attribute", 40.0),
            ("rule", 20.0),
            ("layer", 20.0),
            ("revert", 30.0),
            ("rollback", 40.0),
        ] {
            assert_eq!(style(html, id).font_size, size, "{id}");
        }
    }

    #[test]
    fn svg_font_attributes_inherit_and_resolve_current_custom_properties() {
        let computed = style(
            r#"<style>#target{--size:2em;--family:'SVG Alias',serif}</style>
            <svg font-size=20 font-weight=700><text id=target font-size="var(--size)" font-family="var(--family)" letter-spacing=2 word-spacing=-1>T</text></svg>"#,
            "target",
        );
        assert_eq!(computed.font_size, 40.0);
        assert_eq!(computed.font_weight, 700);
        assert!(computed.font_family.contains("SVG Alias"));
        assert_eq!(computed.letter_spacing, 2.0);
        assert_eq!(computed.word_spacing, -1.0);
    }

    #[test]
    fn presentation_values_cannot_inject_declarations_or_importance() {
        for value in [
            "40 !important",
            "40;",
            "40;display:none",
            "calc(40px);font-weight:900",
        ] {
            let html = format!("<svg><text id=target font-size=\"{value}\">T</text></svg>");
            let computed = style(&html, "target");
            assert_eq!(
                computed.font_size,
                ComputedStyle::initial().font_size,
                "{value}"
            );
            assert_ne!(computed.display, Display::None);
        }
        assert_eq!(
            style("<div id=target font-size=40>T</div>", "target").font_size,
            ComputedStyle::initial().font_size
        );
    }

    #[test]
    fn svg_presentation_attributes_do_not_apply_to_generated_pseudo_elements() {
        let dom = crate::engine::dom::parse(
            "<svg font-size=20><text id=target font-size=2em>T</text></svg>",
        );
        let node = Node::descendants(&dom.document)
            .find(|node| node.attr("id").as_deref() == Some("target"))
            .unwrap();
        let mut styles = StyleSet::from_dom(&dom, &[], 800.0);
        let computed = styles
            .computed_style_for_pseudo(&node, PseudoElement::Before)
            .unwrap();
        assert_eq!(
            computed.font_size, 40.0,
            "pseudo inherits the origin's font, not a second relative attribute application"
        );
    }
}
