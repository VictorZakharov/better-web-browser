//! Bounded opt-in benchmark diagnostics collected beside the renderer-owned DOM and styles.
mod image_clipping;

use crate::engine::{DisplayItem, LayoutOutput, Page};
use crate::limits::{MAX_PAGE_DIAGNOSTIC_BYTES, bounded_utf8_prefix};
use crate::renderer_protocol::{
    AttributeDiagnostics, CustomPropertyDiagnostics, NodeDiagnostics, NodeIdentityDiagnostics,
    PageDiagnostics, ResourceDiagnostics, SelectorDiagnostics, StyleDiagnostics,
};

const MAX_MATCHES_PER_SELECTOR: usize = 32;
const MAX_ATTRIBUTES_PER_NODE: usize = 64;
const MAX_DIAGNOSTIC_TEXT_BYTES: usize = 512;

pub(super) fn collect(
    page: &Page,
    layout: &LayoutOutput,
    selectors: &[String],
    style_viewport_width: f32,
    viewport_height: f32,
) -> PageDiagnostics {
    if selectors.is_empty() {
        return PageDiagnostics::default();
    }
    let Some(styles) = page.cached_style_for_viewport(style_viewport_width, viewport_height) else {
        return error("computed styles are unavailable");
    };
    // Rendering leaves what is below `display: none` unstyled; a copy computes what is asked for.
    let mut hidden = None;
    let diagnostics = PageDiagnostics {
        error: None,
        selectors: selectors
            .iter()
            .map(|selector| {
                let Some(nodes) = styles.query_selector_all(&page.dom, selector) else {
                    return SelectorDiagnostics {
                        selector: selector.clone(),
                        error: Some("invalid selector".into()),
                        ..SelectorDiagnostics::default()
                    };
                };
                let total_matches = nodes.len() as u64;
                let matches = nodes
                    .into_iter()
                    .take(MAX_MATCHES_PER_SELECTOR)
                    .filter_map(|node| {
                        let style = match styles.style_if_computed(&node) {
                            Some(style) => style,
                            None => hidden
                                .get_or_insert_with(|| styles.fork())
                                .computed_style_for_node(&node)?,
                        };
                        Some(node_details(page, layout, style, &node))
                    })
                    .collect::<Vec<_>>();
                SelectorDiagnostics {
                    selector: selector.clone(),
                    error: None,
                    total_matches,
                    truncated: total_matches > MAX_MATCHES_PER_SELECTOR as u64,
                    matches,
                }
            })
            .collect(),
    };
    match serde_json::to_vec(&diagnostics.to_json()) {
        Ok(bytes) if bytes.len() <= MAX_PAGE_DIAGNOSTIC_BYTES => diagnostics,
        _ => error("page diagnostics exceeded the renderer output budget"),
    }
}

fn node_details(
    page: &Page,
    layout: &LayoutOutput,
    style: &crate::engine::css::ComputedStyle,
    node: &crate::engine::dom::NodeRef,
) -> NodeDiagnostics {
    let (custom_property_count, custom_properties) =
        crate::engine::css::diagnostic_custom_properties(style);
    let control_rect = layout.items.iter().find_map(|item| match item {
        DisplayItem::Control(control) if control.node_id == node.id() => Some(control.rect),
        _ => None,
    });
    let painted_background_radius = layout.node_bounds.get(&node.id()).and_then(|bounds| {
        layout.items.iter().find_map(|item| match item {
            DisplayItem::SolidRect {
                rect,
                color,
                radius,
            } if rect == bounds && *color == style.background_color => Some(*radius),
            _ => None,
        })
    });
    let shadow_root = node.shadow_root().map(|root| {
        let child_count = root.children.borrow().len() as u64;
        let descendant_count = crate::engine::dom::Node::descendants(&root).skip(1).count() as u64;
        let text_length = root.text_content().chars().count() as u64;
        crate::renderer_protocol::ShadowRootDiagnostics {
            child_count,
            descendant_count,
            text_length,
        }
    });
    let node_attributes = node.attributes();
    let attribute_count = node_attributes.len() as u64;
    let attributes = node_attributes
        .into_iter()
        .take(MAX_ATTRIBUTES_PER_NODE)
        .map(|attribute| AttributeDiagnostics {
            name: diagnostic_text(&attribute.name.local),
            value: diagnostic_text(&attribute.value),
        })
        .collect::<Vec<_>>();
    NodeDiagnostics {
        node_id: node.id().to_wire(),
        tag: node.tag_name().map(diagnostic_text),
        id: node.attr("id").map(|value| diagnostic_text(&value)),
        class: node.attr("class").map(|value| diagnostic_text(&value)),
        attribute_count,
        attributes_truncated: attribute_count > attributes.len() as u64,
        attributes,
        parent: node.parent().map(|parent| node_identity(&parent)),
        composed_parent: crate::engine::dom::Node::composed_parent(node)
            .map(|parent| node_identity(&parent)),
        child_count: node.children.borrow().len() as u64,
        text_length: node.text_content().chars().count() as u64,
        shadow_root,
        element_image: resource_details(page, layout, page.image_url(node).as_deref()),
        style: StyleDiagnostics {
            display: debug_keyword(style.display),
            position: debug_keyword(style.position),
            float: debug_keyword(style.float),
            flex_direction: debug_keyword(style.flex_direction),
            flex_wrap: style.flex_wrap,
            flex_grow: style.flex_grow,
            flex_shrink: style.flex_shrink,
            flex_basis: diagnostic_debug(style.flex_basis.clone()),
            align_items: debug_keyword(style.align_items),
            justify_content: debug_keyword(style.justify_content),
            visibility: style.visibility,
            opacity: style.opacity,
            overflow_hidden: style.overflow_hidden,
            list_style_type: debug_keyword(style.list_style_type),
            width: diagnostic_debug(style.width.clone()),
            height: diagnostic_debug(style.height.clone()),
            min_width: diagnostic_debug(style.min_width.clone()),
            max_width: diagnostic_debug(style.max_width.clone()),
            min_height: diagnostic_debug(style.min_height.clone()),
            max_height: diagnostic_debug(style.max_height.clone()),
            border_radius: diagnostic_debug(style.border_radius.clone()),
            background_color: color_hex(style.background_color),
            background_image: resource_details(page, layout, style.background_image.as_deref()),
            mask_image: resource_details(page, layout, style.mask_image.as_deref()),
            custom_property_count,
            custom_properties_truncated: custom_property_count > custom_properties.len() as u64,
            custom_properties: custom_properties
                .into_iter()
                .map(|(name, value)| CustomPropertyDiagnostics {
                    name: diagnostic_text(&name),
                    value: diagnostic_text(&value),
                })
                .collect(),
        },
        layout_rect: layout.node_bounds.get(&node.id()).copied(),
        control_rect,
        painted_background_radius,
    }
}

fn node_identity(node: &crate::engine::dom::NodeRef) -> NodeIdentityDiagnostics {
    NodeIdentityDiagnostics {
        tag: node.tag_name().map(diagnostic_text),
        id: node.attr("id").map(|value| diagnostic_text(&value)),
        class: node.attr("class").map(|value| diagnostic_text(&value)),
    }
}

fn resource_details(
    page: &Page,
    layout: &LayoutOutput,
    url: Option<&str>,
) -> Option<ResourceDiagnostics> {
    let url = url?;
    let decoded = page.images.get(url);
    let kind = url.split_once(':').map(|(scheme, _)| scheme).unwrap_or("");
    let nontransparent_pixels = decoded.map(|image| {
        image
            .bgra
            .chunks_exact(4)
            .filter(|pixel| pixel[3] != 0)
            .count() as u64
    });
    let paint_rects = layout
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Image {
                rect,
                url: item_url,
                ..
            } if item_url == url => Some(*rect),
            DisplayItem::BackgroundImage {
                clip_rect,
                url: item_url,
                ..
            } if item_url == url => Some(*clip_rect),
            _ => None,
        })
        .take(8)
        .collect();
    let control_rects = layout
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Control(control) if control.icon_url.as_deref() == Some(url) => {
                Some(control.rect)
            }
            _ => None,
        })
        .take(8)
        .collect();
    Some(ResourceDiagnostics {
        kind: diagnostic_text(kind),
        url: (!url.starts_with("data:")).then(|| diagnostic_text(url)),
        data_prefix: url
            .starts_with("data:")
            .then(|| url.chars().take(240).collect()),
        decoded: decoded.is_some(),
        width: decoded.map(|image| image.width),
        height: decoded.map(|image| image.height),
        nontransparent_pixels,
        paint_rects,
        clipped_paint_rects: image_clipping::rects(&layout.items, url),
        control_rects,
    })
}

fn error(message: &str) -> PageDiagnostics {
    PageDiagnostics {
        error: Some(message.into()),
        selectors: Vec::new(),
    }
}

fn diagnostic_text(value: &str) -> String {
    bounded_utf8_prefix(value, MAX_DIAGNOSTIC_TEXT_BYTES)
        .0
        .to_string()
}

fn diagnostic_debug(value: impl std::fmt::Debug) -> String {
    diagnostic_text(&format!("{value:?}"))
}

fn debug_keyword(value: impl std::fmt::Debug) -> String {
    diagnostic_debug(value).to_ascii_lowercase()
}

fn color_hex(color: crate::engine::css::Color) -> String {
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        color.red, color.green, color.blue, color.alpha
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_element_in_a_closed_menu_is_described_without_styling_the_page() {
        let mut page = Page::parse(
            "<nav style='display:none;color:red'><button id=inside>x</button></nav>",
            "https://example.test/",
        );
        page.refresh_resources_for_viewport(800.0, 600.0);
        let styled = page
            .cached_style_for_viewport(800.0, 600.0)
            .unwrap()
            .styles
            .len();
        let found = collect(
            &page,
            &LayoutOutput::default(),
            &["#inside".into()],
            800.0,
            600.0,
        );
        assert_eq!(found.selectors[0].matches.len(), 1);
        let after = page.cached_style_for_viewport(800.0, 600.0).unwrap();
        assert_eq!(after.styles.len(), styled);
    }
}
