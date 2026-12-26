use super::*;
mod select;
pub(super) use select::{SelectData, select_data};

/// Whether an `input` element is an image button that has an image.
pub(super) fn is_image_button(node: &NodeRef) -> bool {
    node.attr("type")
        .is_some_and(|kind| kind.eq_ignore_ascii_case("image"))
        && node.attr("src").is_some_and(|src| !src.trim().is_empty())
}

pub(super) fn input_control_data(node: &NodeRef) -> Option<(ControlKind, String)> {
    match node.tag_name()? {
        "select" => Some((ControlKind::Select, select_data(node).value())),
        "textarea" => Some((ControlKind::TextArea, node.textarea_api_value())),
        "button" => {
            let kind = match node.attr("type").as_deref() {
                Some(value) if value.eq_ignore_ascii_case("button") => ControlKind::Button,
                Some(value) if value.eq_ignore_ascii_case("reset") => ControlKind::Reset,
                _ => ControlKind::Submit,
            };
            Some((kind, node.text_content().trim().to_string()))
        }
        "input" => input_element_data(node),
        _ => None,
    }
}

fn input_element_data(node: &NodeRef) -> Option<(ControlKind, String)> {
    let input_type = node
        .attr("type")
        .unwrap_or_else(|| "text".into())
        .to_ascii_lowercase();
    if input_type == "hidden" || is_image_button(node) {
        return None;
    }
    // Live control state owns the painted value; pristine controls mirror
    // their default through the same accessor scripted getters use.
    let value = match input_type.as_str() {
        "file" => file_names_label(node),
        "image" => node.attr("alt").unwrap_or_default(),
        _ => node.input_display_value(),
    };
    Some((input_control_kind(&input_type), value))
}

fn input_control_kind(input_type: &str) -> ControlKind {
    match input_type {
        "checkbox" => ControlKind::Checkbox,
        "radio" => ControlKind::Radio,
        "file" => ControlKind::File,
        "password" => ControlKind::Password,
        "search" => ControlKind::Search,
        "submit" | "image" => ControlKind::Submit,
        "button" => ControlKind::Button,
        "reset" => ControlKind::Reset,
        _ => ControlKind::Text,
    }
}

fn file_names_label(node: &NodeRef) -> String {
    let names = node.control_state_snapshot().file_names;
    match names.as_slice() {
        [] => String::new(),
        [name] => name.clone(),
        [first, rest @ ..] => format!("{first} (+{})", rest.len()),
    }
}

pub(super) fn checkable_state(
    node: &NodeRef,
    style: &ComputedStyle,
    kind: ControlKind,
) -> Option<CheckableState> {
    kind.is_checkable().then(|| CheckableState {
        checked: node.checked(),
        indeterminate: kind == ControlKind::Checkbox && node.indeterminate(),
        disabled: crate::engine::css::selector_match::is_disabled(node),
        appearance: style.appearance != Appearance::None,
        accent: style.accent_color.resolve(style.color),
    })
}

/// Invalid-and-reported feedback for a control, for native presentation.
/// Uses the cached pattern verdict: layout never re-enters script.
pub(super) fn control_feedback(node: &NodeRef) -> (bool, String) {
    use crate::engine::dom::node::control_validity::{self, PatternSource};
    if !control_validity::will_validate(node) {
        return (false, String::new());
    }
    if !node.control_state_snapshot().reported {
        return (false, String::new());
    }
    let flags = control_validity::validity_of(node, &PatternSource::Cached);
    if flags.valid() {
        return (false, String::new());
    }
    (true, control_validity::validation_message(node, &flags))
}

pub(super) fn input_control_label(node: &NodeRef, kind: ControlKind, value: &str) -> String {
    if kind == ControlKind::File {
        return file_button_label(node, value);
    }
    let default_label = match kind {
        ControlKind::Submit => "Submit",
        ControlKind::Reset => "Reset",
        _ => "",
    };
    // HTML input button labels use value, including an explicitly empty value.
    // Accessible names and tooltips are not substitute visual button labels.
    if value.is_empty() && node.tag_name() == Some("input") && node.attr("value").is_none() {
        default_label.to_string()
    } else {
        value.to_string()
    }
}

fn file_button_label(node: &NodeRef, value: &str) -> String {
    let choose = if node.attr("multiple").is_some() {
        "Choose Files"
    } else {
        "Choose File"
    };
    if value.is_empty() {
        choose.to_string()
    } else {
        format!("{choose}  {value}")
    }
}

pub(super) fn default_control_content_height(
    node: &NodeRef,
    kind: &ControlKind,
    style: &ComputedStyle,
) -> f32 {
    match kind {
        ControlKind::Checkbox | ControlKind::Radio => 13.0,
        ControlKind::Select => style.line_height + 10.0,
        ControlKind::Submit | ControlKind::Button | ControlKind::Reset | ControlKind::File => 30.0,
        ControlKind::TextArea => {
            node.attr("rows")
                .and_then(|rows| rows.parse::<f32>().ok())
                .unwrap_or(2.0)
                * style.line_height
                + 10.0
        }
        // Text controls derive their auto content box from the line box. CSS padding and borders
        // are added exactly once by normal replaced-element sizing.
        _ => style.line_height,
    }
}

pub(super) fn nearest_form(node: &NodeRef) -> Option<NodeRef> {
    if let Some(form_id) = node.attr("form") {
        let mut root = node.clone();
        while let Some(parent) = root.parent() {
            root = parent;
        }
        if let Some(form) = Node::descendants(&root).find(|candidate| {
            candidate.tag_name() == Some("form")
                && candidate.attr("id").as_deref() == Some(form_id.as_str())
        }) {
            return Some(form);
        }
    }
    let mut ancestor = node.parent();
    while let Some(candidate) = ancestor {
        if candidate.tag_name() == Some("form") {
            return Some(candidate);
        }
        ancestor = candidate.parent();
    }
    None
}

pub(super) fn collect_forms(page: &Page) -> HashMap<NodeId, FormSpec> {
    let forms: Vec<_> = page.dom.elements_named("form").collect();
    if forms.is_empty() {
        return HashMap::new();
    }
    // One walk serves every form of the document.
    let mut hidden_fields = HashMap::<NodeId, Vec<(String, String)>>::new();
    for input in page.dom.elements_named("input") {
        if input
            .attr("type")
            .is_some_and(|kind| kind.eq_ignore_ascii_case("hidden"))
            && let Some(name) = input.attr("name")
            && let Some(form) = nearest_form(&input)
        {
            hidden_fields
                .entry(form.id())
                .or_default()
                .push((name, input.attr("value").unwrap_or_default()));
        }
    }
    forms
        .into_iter()
        .map(|form| {
            let node_id = node_id(&form);
            let action = form
                .attr("action")
                .and_then(|action| resolve_url(&page.source_url, &action))
                .unwrap_or_else(|| page.source_url.clone());
            let method = form
                .attr("method")
                .unwrap_or_else(|| "get".into())
                .to_ascii_lowercase();
            let hidden_fields = hidden_fields.remove(&form.id()).unwrap_or_default();
            (
                node_id,
                FormSpec {
                    node_id,
                    action,
                    method,
                    hidden_fields,
                },
            )
        })
        .collect()
}
