//! The pseudo-classes without arguments that a compound selector requires, as a small set.

/// Declared in the order they are checked against an element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(in crate::engine::css) enum PseudoClass {
    AnyLink,
    /// `:link` and `:visited` further split `:any-link` by the visited-style pass.
    Unvisited,
    Visited,
    Root,
    Scope,
    Enabled,
    Disabled,
    ReadWrite,
    ReadOnly,
    Hover,
    Focus,
    FocusWithin,
    Checked,
    Indeterminate,
    Valid,
    PlaceholderShown,
    Invalid,
    Required,
    Optional,
    InRange,
    OutOfRange,
    Fullscreen,
    PopoverOpen,
    HasSlotted,
    Empty,
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    OnlyOfType,
}

use PseudoClass::*;

const ALL: [PseudoClass; 31] = [
    AnyLink,
    Unvisited,
    Visited,
    Root,
    Scope,
    Enabled,
    Disabled,
    ReadWrite,
    ReadOnly,
    Hover,
    Focus,
    FocusWithin,
    Checked,
    Indeterminate,
    Valid,
    PlaceholderShown,
    Invalid,
    Required,
    Optional,
    InRange,
    OutOfRange,
    Fullscreen,
    PopoverOpen,
    HasSlotted,
    Empty,
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    OnlyOfType,
];

/// What each name requires. `:active` and `:focus-visible` are valid but never match; the
/// selector parser handles them.
const NAMES: [(&str, PseudoClasses); 31] = [
    ("any-link", PseudoClasses::of(&[AnyLink])),
    ("link", PseudoClasses::of(&[AnyLink, Unvisited])),
    ("visited", PseudoClasses::of(&[AnyLink, Visited])),
    ("first-child", PseudoClasses::of(&[FirstChild])),
    ("first-of-type", PseudoClasses::of(&[FirstOfType])),
    ("last-child", PseudoClasses::of(&[LastChild])),
    ("last-of-type", PseudoClasses::of(&[LastOfType])),
    ("only-child", PseudoClasses::of(&[OnlyChild])),
    ("only-of-type", PseudoClasses::of(&[OnlyOfType])),
    ("empty", PseudoClasses::of(&[Empty])),
    ("has-slotted", PseudoClasses::of(&[HasSlotted])),
    ("root", PseudoClasses::of(&[Root])),
    ("scope", PseudoClasses::of(&[Scope])),
    ("enabled", PseudoClasses::of(&[Enabled])),
    ("disabled", PseudoClasses::of(&[Disabled])),
    ("read-write", PseudoClasses::of(&[ReadWrite])),
    ("read-only", PseudoClasses::of(&[ReadOnly])),
    ("fullscreen", PseudoClasses::of(&[Fullscreen])),
    ("popover-open", PseudoClasses::of(&[PopoverOpen])),
    ("hover", PseudoClasses::of(&[Hover])),
    ("focus", PseudoClasses::of(&[Focus])),
    ("focus-within", PseudoClasses::of(&[FocusWithin])),
    ("checked", PseudoClasses::of(&[Checked])),
    ("indeterminate", PseudoClasses::of(&[Indeterminate])),
    ("valid", PseudoClasses::of(&[Valid])),
    ("placeholder-shown", PseudoClasses::of(&[PlaceholderShown])),
    ("invalid", PseudoClasses::of(&[Invalid])),
    ("required", PseudoClasses::of(&[Required])),
    ("optional", PseudoClasses::of(&[Optional])),
    ("in-range", PseudoClasses::of(&[InRange])),
    ("out-of-range", PseudoClasses::of(&[OutOfRange])),
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::engine::css) struct PseudoClasses(u32);

impl PseudoClasses {
    /// Classes that compare an element's place among its siblings.
    pub(in crate::engine::css) const POSITIONAL: Self = Self::of(&[
        FirstChild,
        LastChild,
        OnlyChild,
        FirstOfType,
        LastOfType,
        OnlyOfType,
    ]);

    pub(in crate::engine::css) const fn of(classes: &[PseudoClass]) -> Self {
        let mut bits = 0;
        let mut index = 0;
        while index < classes.len() {
            bits |= 1 << classes[index] as u8;
            index += 1;
        }
        Self(bits)
    }

    pub(in crate::engine::css) fn named(name: &str) -> Option<Self> {
        let entry = NAMES.iter().find(|(known, _)| *known == name);
        entry.map(|(_, classes)| *classes)
    }

    pub(in crate::engine::css) fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub(in crate::engine::css) const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub(in crate::engine::css) const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }


    pub(in crate::engine::css) fn iter(self) -> impl Iterator<Item = PseudoClass> {
        let mut bits = self.0;
        std::iter::from_fn(move || {
            let class = *ALL.get(bits.trailing_zeros() as usize)?;
            bits &= bits - 1;
            Some(class)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_iterate_every_member_in_check_order() {
        assert_eq!(PseudoClasses::of(&ALL).iter().collect::<Vec<_>>(), ALL);
        assert!(PseudoClasses::default().iter().next().is_none());
        let link = PseudoClasses::named("link").unwrap();
        assert_eq!(link.iter().collect::<Vec<_>>(), [AnyLink, Unvisited]);
    }
}
