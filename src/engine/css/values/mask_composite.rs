//! How a mask layer combines with the layers below it.
//! https://drafts.csswg.org/css-masking-1/#the-mask-composite

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaskComposite {
    #[default]
    Add,
    Subtract,
    Intersect,
    Exclude,
}

impl MaskComposite {
    /// `legacy` accepts the `-webkit-mask-composite` keywords.
    /// https://compat.spec.whatwg.org/#the-webkit-mask-composite-property
    pub(crate) fn parse(value: &str, legacy: bool) -> Option<Self> {
        [Self::Add, Self::Subtract, Self::Intersect, Self::Exclude]
            .into_iter()
            .find(|operator| {
                operator.css_text() == value || legacy && operator.legacy_text() == value
            })
    }

    const fn legacy_text(self) -> &'static str {
        match self {
            Self::Add => "source-over",
            Self::Subtract => "source-out",
            Self::Intersect => "source-in",
            Self::Exclude => "xor",
        }
    }

    pub(crate) const fn css_text(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Intersect => "intersect",
            Self::Exclude => "exclude",
        }
    }

    /// Porter-Duff coverage of `source` over the layers below it.
    pub(crate) fn combine(self, source: u8, below: u8) -> u8 {
        let product = |a: u8, b: u8| (u16::from(a) * u16::from(b) + 127) / 255;
        let total = match self {
            Self::Add => u16::from(source) + u16::from(below) - product(source, below),
            Self::Subtract => product(source, 255 - below),
            Self::Intersect => product(source, below),
            Self::Exclude => product(source, 255 - below) + product(below, 255 - source),
        };
        total.min(255) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operators_match_their_coverage_and_legacy_names() {
        for (name, legacy, expected) in [
            ("add", "source-over", 192),
            ("subtract", "source-out", 64),
            ("intersect", "source-in", 64),
            ("exclude", "xor", 128),
        ] {
            let operator = MaskComposite::parse(name, false).unwrap();
            assert_eq!(MaskComposite::parse(legacy, true), Some(operator));
            assert_eq!(MaskComposite::parse(legacy, false), None);
            assert!(operator.combine(128, 128).abs_diff(expected) <= 1, "{name}");
            assert_eq!(operator.css_text(), name);
        }
        assert_eq!(MaskComposite::Intersect.combine(255, 0), 0);
        assert_eq!(MaskComposite::Subtract.combine(255, 255), 0);
    }
}
