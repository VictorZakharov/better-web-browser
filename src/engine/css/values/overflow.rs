//! Preserve both overflow axes through the cascade and CSSOM serialization.
use super::ComputedStyle;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overflow {
    #[default]
    Visible,
    Hidden,
    Clip,
    Scroll,
    Auto,
}

impl Overflow {
    pub(in crate::engine::css) fn declaration_valid(property: &str, value: &str) -> bool {
        let words = value.split_ascii_whitespace().collect::<Vec<_>>();
        let maximum = if property == "overflow" { 2 } else { 1 };
        !words.is_empty()
            && words.len() <= maximum
            && words.iter().all(|word| Self::parse(word).is_some())
    }

    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "visible" => Self::Visible,
            "hidden" => Self::Hidden,
            "clip" => Self::Clip,
            "scroll" => Self::Scroll,
            "auto" => Self::Auto,
            _ => return None,
        })
    }

    fn text(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Hidden => "hidden",
            Self::Clip => "clip",
            Self::Scroll => "scroll",
            Self::Auto => "auto",
        }
    }

    pub(crate) fn scrollable(self) -> bool {
        !matches!(self, Self::Visible | Self::Clip)
    }

    fn computed(self, other: Self) -> Self {
        // https://drafts.csswg.org/css-overflow-3/#overflow-properties
        match (self, other.scrollable()) {
            (Self::Visible, true) => Self::Auto,
            (Self::Clip, true) => Self::Hidden,
            _ => self,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OverflowAxes {
    x: Overflow,
    y: Overflow,
}

impl ComputedStyle {
    pub(crate) fn overflow_axes(&self) -> (Overflow, Overflow) {
        (
            self.overflow.x.computed(self.overflow.y),
            self.overflow.y.computed(self.overflow.x),
        )
    }
    pub(crate) fn overflow_establishes_formatting_context(&self) -> bool {
        self.overflow.x.computed(self.overflow.y).scrollable()
            || self.overflow.y.computed(self.overflow.x).scrollable()
    }
    pub(crate) fn apply_overflow(&mut self, property: &str, value: &str) {
        let mut words = value.split_ascii_whitespace();
        let Some(first) = words.next().and_then(Overflow::parse) else {
            return;
        };
        let second = words.next();
        if words.next().is_some() || (property != "overflow" && second.is_some()) {
            return;
        }
        let second = match second {
            Some(value) => match Overflow::parse(value) {
                Some(value) => value,
                None => return,
            },
            None => first,
        };
        if property != "overflow-y" {
            self.overflow.x = first;
        }
        if property != "overflow-x" {
            self.overflow.y = second;
        }
        self.refresh_overflow_clip();
    }

    pub(crate) fn copy_overflow(&mut self, property: &str, source: &Self) {
        if property != "overflow-y" {
            self.overflow.x = source.overflow.x.computed(source.overflow.y);
        }
        if property != "overflow-x" {
            self.overflow.y = source.overflow.y.computed(source.overflow.x);
        }
        self.refresh_overflow_clip();
    }

    /// `overflow: hidden`, for user-agent defaults.
    pub(crate) fn hide_overflow(&mut self) {
        self.overflow.x = Overflow::Hidden;
        self.overflow.y = Overflow::Hidden;
        self.refresh_overflow_clip();
    }

    fn refresh_overflow_clip(&mut self) {
        let (x, y) = self.overflow_axes();
        self.overflow_hidden = x != Overflow::Visible || y != Overflow::Visible;
    }

    pub(crate) fn serialize_overflow(&self, property: &str) -> String {
        let x = self.overflow.x.computed(self.overflow.y).text();
        let y = self.overflow.y.computed(self.overflow.x).text();
        match property {
            "overflow-x" => x.into(),
            "overflow-y" => y.into(),
            _ if x == y => x.into(),
            _ => format!("{x} {y}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_axes_survive_computation_and_longhand_changes() {
        let mut style = ComputedStyle::initial();
        style.apply_overflow("overflow", "clip auto");
        assert_eq!(style.serialize_overflow("overflow"), "hidden auto");
        style.apply_overflow("overflow-y", "visible");
        assert_eq!(style.serialize_overflow("overflow"), "clip visible");
        style.apply_overflow("overflow", "scroll invalid");
        assert_eq!(style.serialize_overflow("overflow"), "clip visible");
        let mut inherited = ComputedStyle::initial();
        inherited.copy_overflow("overflow", &style);
        assert_eq!(inherited.serialize_overflow("overflow"), "clip visible");
        assert!(
            !inherited.layout_equivalent(&ComputedStyle::initial()),
            "clipping changes invalidate the viewport overflow extent"
        );
    }
}
