//! One entry per property: how a declaration applies, how CSS-wide keywords copy it, how CSSOM
//! prints it, and which values `CSS.supports()` accepts. The cascade, `css_wide`, `cssom` and
//! `supports` all read this table, so a property is added in one place.

use super::*;

/// A declaration being applied, with the context its value can refer to.
pub(super) struct Declared<'a> {
    pub(super) name: &'a str,
    pub(super) value: &'a str,
    pub(super) parent: Option<&'a ComputedStyle>,
    pub(super) base_url: &'a str,
    pub(super) viewport_width: f32,
    pub(super) viewport_height: f32,
}

impl Declared<'_> {
    pub(super) fn inherited_font_size(&self) -> f32 {
        self.parent.map_or_else(
            || ComputedStyle::initial().font_size,
            |style| style.font_size,
        )
    }
}

/// A lower-case value being checked for `CSS.supports()` or CSSOM.
pub(in crate::engine::css) struct Candidate<'a> {
    pub(in crate::engine::css) name: &'a str,
    pub(in crate::engine::css) value: &'a str,
    /// The value as written, for names that are case-sensitive.
    pub(in crate::engine::css) authored: &'a str,
    /// CSSOM keeps declarations whose rendering is incomplete; a feature query declines them.
    pub(in crate::engine::css) keep_incomplete: bool,
}

type Apply = fn(&mut ComputedStyle, &Declared<'_>);
type Copy = fn(&mut ComputedStyle, &ComputedStyle, &str);
type CssText = fn(&ComputedStyle, &str) -> String;
type Accepts = fn(&Candidate<'_>) -> bool;

pub(in crate::engine::css) struct Property {
    /// The standard name, then aliases that apply and copy the same way.
    names: &'static [&'static str],
    pub(in crate::engine::css) inherited: bool,
    /// The property has some effect, but a feature query must not select author branches with it.
    pub(in crate::engine::css) rendering_incomplete: bool,
    apply: Option<Apply>,
    copy: Option<Copy>,
    css_text: Option<CssText>,
    aliases_have_css_text: bool,
    accepts: Option<Accepts>,
}

impl Property {
    pub(super) const fn new(names: &'static [&'static str]) -> Self {
        Self {
            names,
            inherited: false,
            rendering_incomplete: false,
            apply: None,
            copy: None,
            css_text: None,
            aliases_have_css_text: false,
            accepts: None,
        }
    }

    pub(super) const fn inherited(mut self) -> Self {
        self.inherited = true;
        self
    }

    pub(super) const fn rendering_incomplete(mut self) -> Self {
        self.rendering_incomplete = true;
        self
    }

    pub(super) const fn apply(mut self, apply: Apply) -> Self {
        self.apply = Some(apply);
        self
    }

    pub(super) const fn copy(mut self, copy: Copy) -> Self {
        self.copy = Some(copy);
        self
    }

    /// Computed-value text, for the standard name only: aliases stay out of CSSOM.
    pub(super) const fn css_text(mut self, css_text: CssText) -> Self {
        self.css_text = Some(css_text);
        self
    }

    pub(super) const fn css_text_for_aliases(mut self) -> Self {
        self.aliases_have_css_text = true;
        self
    }

    /// Without this, a feature query declines every value and CSSOM checks only its tokens.
    pub(super) const fn accepts(mut self, accepts: Accepts) -> Self {
        self.accepts = Some(accepts);
        self
    }

    /// Whether a CSS-wide keyword can set this property, which is what "supported" means here.
    pub(in crate::engine::css) fn is_supported(&self) -> bool {
        self.copy.is_some()
    }

    pub(super) fn apply_value(&self, style: &mut ComputedStyle, declared: &Declared<'_>) {
        if let Some(apply) = self.apply {
            apply(style, declared);
        }
    }

    pub(in crate::engine::css) fn copy_value(
        &self,
        style: &mut ComputedStyle,
        source: &ComputedStyle,
        name: &str,
    ) {
        if let Some(copy) = self.copy {
            copy(style, source, name);
        }
    }

    pub(in crate::engine::css) fn computed_text(
        &self,
        style: &ComputedStyle,
        name: &str,
    ) -> Option<String> {
        let exposed = self.aliases_have_css_text || self.names[0] == name;
        self.css_text
            .filter(|_| exposed)
            .map(|css_text| css_text(style, name))
    }

    pub(in crate::engine::css) fn accepts_value(&self, candidate: &Candidate<'_>) -> bool {
        match self.accepts {
            Some(accepts) => accepts(candidate),
            None => candidate.keep_incomplete && self.is_supported(),
        }
    }
}

const FAMILIES: [&[Property]; 10] = [
    &[ALL],
    alignment::PROPERTIES,
    backgrounds::PROPERTIES,
    borders::PROPERTIES,
    boxes::PROPERTIES,
    flex::PROPERTIES,
    grid::PROPERTIES,
    paint::PROPERTIES,
    text::PROPERTIES,
    timing::PROPERTIES,
];

const ALL: Property = Property::new(&["all"]).copy(|style, source, _| {
    // The all shorthand excludes direction, unicode-bidi and custom properties.
    // https://drafts.csswg.org/css-cascade-5/#all-shorthand
    let custom_properties = Arc::clone(&style.custom_properties);
    let direction = style.direction;
    *style = source.clone();
    style.direction = direction;
    style.custom_properties = custom_properties;
});

/// Names are ASCII and share long prefixes, so the length and the last bytes tell them apart.
/// FNV-1a over the whole name is a few nanoseconds; the default hasher costs several times that,
/// and the cascade looks up every declaration of every matched rule.
#[derive(Clone, Copy, Default)]
struct NameHasher(u64);

impl std::hash::Hasher for NameHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut hash = self.0 ^ 0xcbf2_9ce4_8422_2325;
        for &byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        // The map picks its slot from the low bits and its tag from the high ones.
        self.0 = hash ^ (hash >> 29);
    }
}

type Index = HashMap<&'static str, &'static Property, std::hash::BuildHasherDefault<NameHasher>>;

static INDEX: std::sync::LazyLock<Index> = std::sync::LazyLock::new(|| {
    FAMILIES
        .into_iter()
        .flatten()
        .flat_map(|property| property.names.iter().map(move |name| (*name, property)))
        .collect()
});

/// Property names in declarations are already lower case.
pub(in crate::engine::css) fn property(name: &str) -> Option<&'static Property> {
    INDEX.get(name).copied()
}

/// Keeps the earlier cascade winner when a value does not parse.
pub(super) fn set<T>(target: &mut T, parsed: Option<T>) {
    if let Some(value) = parsed {
        *target = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_belongs_to_one_property() {
        let names = FAMILIES.into_iter().flatten().flat_map(|p| p.names).count();
        assert_eq!(INDEX.len(), names);
        assert!(INDEX.keys().all(|name| *name == name.to_ascii_lowercase()));
    }
}
