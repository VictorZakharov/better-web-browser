//! CSS-wide keyword resolution over the engine's supported computed properties.

use super::properties::{Property, property};
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CssWideKeyword {
    Inherit,
    Initial,
    Unset,
    Revert,
    RevertLayer,
}

impl CssWideKeyword {
    fn parse(value: &str) -> Option<Self> {
        const KEYWORDS: [(&str, CssWideKeyword); 5] = [
            ("inherit", CssWideKeyword::Inherit),
            ("initial", CssWideKeyword::Initial),
            ("unset", CssWideKeyword::Unset),
            ("revert", CssWideKeyword::Revert),
            ("revert-layer", CssWideKeyword::RevertLayer),
        ];
        let value = value.trim();
        KEYWORDS
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(value))
            .map(|(_, keyword)| *keyword)
    }
}

/// Returns whether `value` is a CSS-wide keyword, which leaves an unknown property alone.
pub(super) fn apply_css_wide_keyword(
    style: &mut ComputedStyle,
    name: &str,
    property: Option<&Property>,
    value: &str,
    context: &DeclarationContext<'_>,
) -> bool {
    let Some(keyword) = CssWideKeyword::parse(value) else {
        return false;
    };
    let inherited = property.is_some_and(|property| property.inherited);
    if keyword == CssWideKeyword::Inherit && !inherited {
        cascade::style_reads::note_parent();
    }
    let Some(property) = property else {
        return true;
    };
    let mut copy = |source: &ComputedStyle| property.copy_value(style, source, name);
    let parent = context.parent;
    match keyword {
        CssWideKeyword::Unset if name == "all" => copy(&ComputedStyle::inherit_from(parent)),
        CssWideKeyword::Unset if !inherited => copy(&ComputedStyle::initial()),
        CssWideKeyword::Initial => copy(&ComputedStyle::initial()),
        CssWideKeyword::Inherit | CssWideKeyword::Unset => match parent {
            Some(parent) => copy(parent),
            None => copy(&ComputedStyle::initial()),
        },
        CssWideKeyword::Revert => copy(context.lower_origin),
        CssWideKeyword::RevertLayer => copy(context.layer_start),
    }
    true
}

pub(super) fn supports_css_wide_keyword(name: &str, value: &str) -> bool {
    CssWideKeyword::parse(value).is_some() && is_supported_property(name)
}

pub(super) fn is_supported_property(name: &str) -> bool {
    if let Some(mapping) = super::properties::logical::mapping(name, Direction::Ltr) {
        return is_supported_property(mapping.sides[0]);
    }
    property(name).is_some_and(Property::is_supported)
}
