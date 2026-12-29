use super::Length;

impl Length {
    pub fn resolve(&self, basis: f32, font_size: f32) -> Option<f32> {
        match self {
            Self::Auto | Self::MinContent | Self::MaxContent => None,
            Self::Math(value) => value.resolve(Some(basis), font_size),
            Self::Px(value) => Some(*value),
            Self::Percent(value) => Some(basis * value / 100.0),
            Self::Em(value) => Some(font_size * value),
            // CSS Values 4 section 6.1.1 uses the initial root size outside an element context.
            // Element computed styles normalize rem against their actual root before layout.
            Self::Rem(value) => Some(16.0 * value),
            Self::Vw(value) | Self::Vh(value) | Self::Vmin(value) | Self::Vmax(value) => {
                Some(basis * value / 100.0)
            }
            Self::Calc {
                px,
                percent,
                em,
                rem,
                vw,
                vh,
                vmin,
                vmax,
            } => Some(
                *px + basis * percent / 100.0
                    + font_size * em
                    + 16.0 * rem
                    + basis * vw / 100.0
                    + basis * vh / 100.0
                    + basis * vmin / 100.0
                    + basis * vmax / 100.0,
            ),
        }
    }

    pub(crate) fn has_percentage(&self) -> bool {
        match self {
            Self::Percent(_) => true,
            Self::Calc { percent, .. } => *percent != 0.0,
            Self::Math(value) => value.has_percentage(),
            _ => false,
        }
    }

    /// The number and unit of a length that is a single dimension or percentage.
    pub(in crate::engine::css) fn single_term(&self) -> Option<(f32, &'static str)> {
        Some(match self {
            Self::Px(value) => (*value, "px"),
            Self::Percent(value) => (*value, "%"),
            Self::Em(value) => (*value, "em"),
            Self::Rem(value) => (*value, "rem"),
            Self::Vw(value) => (*value, "vw"),
            Self::Vh(value) => (*value, "vh"),
            Self::Vmin(value) => (*value, "vmin"),
            Self::Vmax(value) => (*value, "vmax"),
            _ => return None,
        })
    }

    /// The terms of an affine calculation, in serialization order.
    pub(in crate::engine::css) fn calculation_terms(&self) -> Option<[(f32, &'static str); 8]> {
        let Self::Calc {
            px,
            percent,
            em,
            rem,
            vw,
            vh,
            vmin,
            vmax,
        } = self
        else {
            return None;
        };
        Some([
            (*px, "px"),
            (*percent, "%"),
            (*em, "em"),
            (*rem, "rem"),
            (*vw, "vw"),
            (*vh, "vh"),
            (*vmin, "vmin"),
            (*vmax, "vmax"),
        ])
    }

    pub(crate) fn resolve_root_font_units(self, root_font_size: f32) -> Self {
        match self {
            Self::Math(value) => value
                .map_lengths(&|length| length.clone().resolve_root_font_units(root_font_size))
                .into_length(),
            Self::Rem(value) => Self::Px(root_font_size * value),
            Self::Calc {
                px,
                percent,
                em,
                rem,
                vw,
                vh,
                vmin,
                vmax,
            } => {
                let px = px + root_font_size * rem;
                if [percent, em, vw, vh, vmin, vmax]
                    .iter()
                    .all(|value| value.abs() <= f32::EPSILON)
                {
                    Self::Px(px)
                } else {
                    Self::Calc {
                        px,
                        percent,
                        em,
                        rem: 0.0,
                        vw,
                        vh,
                        vmin,
                        vmax,
                    }
                }
            }
            value => value,
        }
    }

    /// Whether this length itself, not one inside a math function, has viewport units.
    pub(crate) fn has_viewport_units(&self) -> bool {
        match self {
            Self::Vw(_) | Self::Vh(_) | Self::Vmin(_) | Self::Vmax(_) => true,
            Self::Calc {
                vw, vh, vmin, vmax, ..
            } => [vw, vh, vmin, vmax].iter().any(|value| **value != 0.0),
            _ => false,
        }
    }

    pub(crate) fn resolve_viewport_units(self, width: f32, height: f32) -> Self {
        let width = width.max(1.0);
        let height = height.max(1.0);
        let minimum = width.min(height);
        let maximum = width.max(height);
        if self.has_viewport_units() {
            crate::engine::css::cascade::style_reads::note_viewport();
        }
        match self {
            Self::Math(value) => value
                .map_lengths(&|length| length.clone().resolve_viewport_units(width, height))
                .into_length(),
            Self::Vw(value) => Self::Px(width * value / 100.0),
            Self::Vh(value) => Self::Px(height * value / 100.0),
            Self::Vmin(value) => Self::Px(minimum * value / 100.0),
            Self::Vmax(value) => Self::Px(maximum * value / 100.0),
            Self::Calc {
                px,
                percent,
                em,
                rem,
                vw,
                vh,
                vmin,
                vmax,
            } => Self::Calc {
                px: px
                    + width * vw / 100.0
                    + height * vh / 100.0
                    + minimum * vmin / 100.0
                    + maximum * vmax / 100.0,
                percent,
                em,
                rem,
                vw: 0.0,
                vh: 0.0,
                vmin: 0.0,
                vmax: 0.0,
            },
            value => value,
        }
    }
}
