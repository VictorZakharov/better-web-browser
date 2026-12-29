//! HTML user-agent defaults and rendering-state rules.

use super::values::{LineHeight, LineStyle};
use super::*;

pub(crate) fn user_agent_display(tag: &str) -> Display {
    match tag {
        "html" | "body" | "address" | "article" | "aside" | "blockquote" | "center" | "details"
        | "dialog" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer" | "form"
        | "dd" | "dt" | "header" | "hgroup" | "hr" | "li" | "main" | "menu" | "nav" | "ol"
        | "p" | "pre" | "section" | "summary" | "ul" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            Display::Block
        }
        "table" => Display::Table,
        "tr" => Display::TableRow,
        "td" | "th" => Display::TableCell,
        "caption" => Display::TableCaption,
        "tbody" => Display::TableRowGroup,
        "thead" => Display::TableHeaderGroup,
        "tfoot" => Display::TableFooterGroup,
        "col" => Display::TableColumn,
        "colgroup" => Display::TableColumnGroup,
        // HTML defines slot as a box-tree-transparent insertion point. Its assigned nodes retain
        // their own outer display and participate directly in the host's formatting context.
        "slot" => Display::Contents,
        "img" | "video" | "audio" | "input" | "button" | "select" | "textarea" | "svg" => {
            Display::InlineBlock
        }
        // https://html.spec.whatwg.org/multipage/rendering.html#hidden-elements
        "area" | "base" | "basefont" | "datalist" | "head" | "link" | "meta" | "noembed"
        | "noframes" | "param" | "rp" | "script" | "style" | "template" | "title" => Display::None,
        _ => Display::Inline,
    }
}

pub(crate) fn is_hidden_by_html_rendering(node: &NodeRef) -> bool {
    if node.tag_name() == Some("dialog") && node.attr("open").is_none() {
        return true;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    if parent.tag_name() != Some("details") || parent.attr("open").is_some() {
        return false;
    }
    let first_summary = parent
        .children
        .borrow()
        .iter()
        .find(|child| child.tag_name() == Some("summary"))
        .cloned();
    first_summary.is_none_or(|summary| summary.id() != node.id())
}

pub(super) fn apply_user_agent_defaults(
    node: &NodeRef,
    style: &mut ComputedStyle,
    parent: Option<&ComputedStyle>,
) {
    let Some(tag) = node.tag_name() else {
        return;
    };
    style.display = user_agent_display(tag);
    if tag == "foreignObject" && node.namespace_uri() == Some("http://www.w3.org/2000/svg") {
        // A block that contains all its contents, sized by its geometry attributes.
        // https://svgwg.org/svg2-draft/styling.html#UAStyleSheet
        style.display = Display::FlowRoot;
        style.position = Position::Relative;
        style.isolated = true;
        style.width = Length::Px(0.0);
        style.height = Length::Px(0.0);
        style.hide_overflow();
    }
    if node.namespace_uri() == Some("http://www.w3.org/1999/xhtml")
        && node.attr("popover").is_some()
    {
        popover_defaults(node, tag, style);
    }
    table_part_alignment(node, tag, style, parent);
    tag_defaults(node, tag, style);
}

/// HTML rendering's popover UA rules participate below the author origin.
/// https://html.spec.whatwg.org/multipage/rendering.html#flow-content-3
fn popover_defaults(node: &NodeRef, tag: &str, style: &mut ComputedStyle) {
    if node.is_popover_open() {
        style.position = Position::Fixed;
        style.top = Length::Px(0.0);
        style.right = Length::Px(0.0);
        style.bottom = Length::Px(0.0);
        style.left = Length::Px(0.0);
        style.margin = uniform_edges(Length::Auto);
        style.background_color = Color::WHITE;
        style.border_width = uniform_edges(Length::Px(2.0));
        style.border_styles = [LineStyle::Solid; 4];
        style.border_colors = [Some(Color::BLACK); 4];
        style.padding = uniform_edges(Length::Em(0.25));
    } else if !(tag == "dialog" && node.attr("open").is_some()) {
        style.display = Display::None;
    }
}

/// HTML's UA rules, not an inherited CSS property: row groups start in the
/// middle and rows/cells inherit their parent's alignment below author rules.
/// https://html.spec.whatwg.org/multipage/rendering.html#tables
fn table_part_alignment(
    node: &NodeRef,
    tag: &str,
    style: &mut ComputedStyle,
    parent: Option<&ComputedStyle>,
) {
    let starts_in_middle = match tag {
        "thead" | "tbody" | "tfoot" => true,
        "tr" => node
            .parent()
            .is_some_and(|parent| parent.tag_name() == Some("table")),
        "td" | "th" => false,
        _ => return,
    };
    let inherited = parent.filter(|_| !starts_in_middle);
    let own = node.attr("valign").and_then(|v| VerticalAlign::parse(&v));
    style.vertical_align = own
        .or(inherited.map(|parent| parent.vertical_align))
        .unwrap_or(VerticalAlign::Middle);
}

/// A flat list of the rules in HTML's suggested style sheet, one arm per element.
fn tag_defaults(node: &NodeRef, tag: &str, style: &mut ComputedStyle) {
    match tag {
        "body" => style.margin = uniform_edges(Length::Px(8.0)),
        "p" => vertical_margins(style, 1.0),
        "blockquote" => {
            style.margin.top = Length::Em(1.0);
            style.margin.right = Length::Px(40.0);
            style.margin.bottom = Length::Em(1.0);
            style.margin.left = Length::Px(40.0);
        }
        "h1" => heading_defaults(style, 2.0, 0.67),
        "h2" => heading_defaults(style, 1.5, 0.83),
        "h3" => heading_defaults(style, 1.17, 1.0),
        "h4" => heading_defaults(style, 1.0, 1.33),
        "h5" => heading_defaults(style, 0.83, 1.67),
        "h6" => heading_defaults(style, 0.67, 2.33),
        "pre" => {
            style.font_family = "Cascadia Mono".into();
            style.white_space = WhiteSpace::Pre;
            vertical_margins(style, 1.0);
        }
        "b" | "strong" => style.font_weight = 700,
        "i" | "em" => style.italic = true,
        "small" => style.font_size *= 0.833,
        "mark" => {
            style.color = Color::BLACK;
            style.background_color = Color::rgb(255, 255, 0);
        }
        "a" => link_defaults(node, style),
        "input" | "button" | "select" | "textarea" => control_defaults(node, tag, style),
        "table" => {
            style.box_sizing = BoxSizing::BorderBox;
            // HTML's suggested UA sheet uses 2px in the separated model.
            // https://html.spec.whatwg.org/multipage/rendering.html#tables-2
            style.border_spacing = [const { Length::Px(2.0) }; 2];
        }
        "center" => style.text_align = TextAlign::Center,
        "th" => {
            style.padding = uniform_edges(Length::Px(1.0));
            style.font_weight = 700;
            style.text_align = TextAlign::Center;
        }
        "td" => style.padding = uniform_edges(Length::Px(1.0)),
        "ul" | "ol" => {
            vertical_margins(style, 1.0);
            style.padding.left = Length::Px(40.0);
        }
        "hr" => {
            style.border_width.top = Length::Px(1.0);
            style.border_styles[0] = LineStyle::Solid;
            vertical_margins(style, 0.5);
        }
        _ => {}
    }
}

fn vertical_margins(style: &mut ComputedStyle, margin: f32) {
    style.margin.top = Length::Em(margin);
    style.margin.bottom = Length::Em(margin);
}

/// HTML's suggested UA style targets :link/:visited, not placeholder anchors.
/// https://html.spec.whatwg.org/multipage/rendering.html#phrasing-content-3
fn link_defaults(node: &NodeRef, style: &mut ComputedStyle) {
    if node.attr("href").is_none() {
        return;
    }
    style.color = if super::selector_match::visited::matches_as_visited(node) {
        Color::rgb(85, 26, 139)
    } else {
        Color::rgb(0, 0, 238)
    };
    style.text_decoration_underline = true;
}

fn control_defaults(node: &NodeRef, tag: &str, style: &mut ComputedStyle) {
    if tag != "select" {
        style.line_height_value = LineHeight::Normal;
    }
    if tag == "button" {
        // HTML's default button styling measures authored sizes at the border box.
        style.box_sizing = BoxSizing::BorderBox;
        style.text_align = TextAlign::Center;
        style.align_content = ContentAlignment::CENTER;
    }
    style.background_color = Color::WHITE;
    style.border_width = uniform_edges(Length::Px(2.0));
    style.border_styles = [LineStyle::Solid; 4];
    style.border_colors = [Some(Color::rgb(118, 118, 118)); 4];
    if tag == "input"
        && node.attr("type").is_some_and(|kind| {
            kind.eq_ignore_ascii_case("checkbox") || kind.eq_ignore_ascii_case("radio")
        })
    {
        style.box_sizing = BoxSizing::BorderBox;
        style.width = Length::Px(13.0);
        style.height = Length::Px(13.0);
        style.margin = Edges {
            top: Length::Px(3.0),
            right: Length::Px(3.0),
            bottom: Length::Px(3.0),
            left: Length::Px(4.0),
        };
        style.padding = uniform_edges(Length::Px(0.0));
        style.border_width = uniform_edges(Length::Px(0.0));
        style.background_color = Color::TRANSPARENT;
    }
}

pub(super) fn heading_defaults(style: &mut ComputedStyle, scale: f32, margin: f32) {
    style.font_size *= scale;
    style.font_weight = 700;
    vertical_margins(style, margin);
}
mod fullscreen;
pub(super) use fullscreen::apply_fullscreen_ua_style;
