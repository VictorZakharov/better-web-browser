//! Per-declaration reuse of `var()` resolution for unchanged custom properties.
//
// Substitution and its computed-value-time validation depend only on the declaration and on the
// custom properties it refers to, directly or through others. Siblings normally share their
// inherited map, which its address shows. An element that sets a property of its own has another
// map, so each outcome also keeps the values it was made from: a card that sets its own colour
// reuses every declaration that does not refer to that colour.
// https://drafts.csswg.org/css-variables-1/#substitute-a-var
use super::*;
use crate::engine::css::cascade::style_reads::{ReadVariables, note_variables};
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use std::sync::Weak;

type CustomProperties = HashMap<String, String>;

#[derive(Clone, Debug, Default)]
pub(in crate::engine::css) struct SubstitutionMemo {
    has_variable_reference: OnceCell<bool>,
    /// The latest first.
    recent: RefCell<Vec<Remembered>>,
}

/// Lists cycle through a few values, such as one colour for each kind of card.
const MAX_REMEMBERED: usize = 4;
const MAX_REFERENCES: usize = 16;
const MAX_REFERENCED_BYTES: usize = 4 * 1024;

#[derive(Clone, Debug)]
struct Remembered {
    // A weak handle keeps the map's allocation reserved, so its address cannot identify a
    // different map while this entry exists.
    properties: Weak<CustomProperties>,
    /// The referenced properties with their values, or `None` for too many of them.
    read: Option<ReadVariables>,
    outcome: Substitution,
}

impl Remembered {
    fn is_for(&self, properties: &Arc<CustomProperties>) -> bool {
        std::ptr::eq(self.properties.as_ptr(), Arc::as_ptr(properties))
    }

    fn holds_for(&self, properties: &CustomProperties) -> bool {
        self.read.as_ref().is_some_and(|read| {
            read.iter()
                .all(|(name, value)| properties.get(name) == value.as_ref())
        })
    }
}

fn referenced(names: Vec<String>, properties: &CustomProperties) -> Option<ReadVariables> {
    let bytes = |name: &String| name.len() + properties.get(name).map_or(0, String::len);
    (names.len() <= MAX_REFERENCES
        && names.iter().map(bytes).sum::<usize>() <= MAX_REFERENCED_BYTES)
        .then(|| {
            let read = names.into_iter().map(|name| {
                let value = properties.get(&name).cloned();
                (name, value)
            });
            read.collect()
        })
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Substitution {
    /// A reference had no value and no fallback.
    Unresolved,
    /// The substituted value does not match the property's grammar.
    Invalid,
    Valid(Rc<str>),
}

impl Declaration {
    pub(super) fn has_variable_reference(&self) -> bool {
        *self
            .substitution
            .has_variable_reference
            .get_or_init(|| self.may_use_var && contains_valid_variable_reference(&self.value))
    }

    pub(super) fn substitute(&self, properties: &Arc<CustomProperties>) -> Substitution {
        let mut recent = self.substitution.recent.borrow_mut();
        if let Some(known) = recent.iter().find(|known| known.is_for(properties)) {
            note_variables(known.read.as_ref());
            return known.outcome.clone();
        }
        if let Some(index) = recent.iter().position(|known| known.holds_for(properties)) {
            recent[..=index].rotate_right(1);
            recent[0].properties = Arc::downgrade(properties);
            note_variables(recent[0].read.as_ref());
            return recent[0].outcome.clone();
        }
        let (value, names) = substitute_and_report(&self.value, properties);
        let outcome = match value {
            None => Substitution::Unresolved,
            // Substitution happens after the cascade chose this declaration. An invalid result
            // cannot resurrect a lower-priority authored value. Validate declarations, not
            // feature-query admission: partially implemented visual properties may deliberately
            // decline CSS.supports without being invalid CSS.
            // https://drafts.csswg.org/css-variables-1/#invalid-at-computed-value-time
            Some(value)
                // A custom property accepts any value, an empty one included.
                if !self.name.starts_with("--")
                    && self.has_variable_reference()
                    && !supports::cssom_declaration_value(&self.name, &value) =>
            {
                Substitution::Invalid
            }
            Some(value) => Substitution::Valid(value.into()),
        };
        let read = referenced(names, properties);
        note_variables(read.as_ref());
        recent.truncate(MAX_REMEMBERED - 1);
        recent.insert(
            0,
            Remembered {
                properties: Arc::downgrade(properties),
                read,
                outcome: outcome.clone(),
            },
        );
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declaration(value: &str) -> Declaration {
        parse_declarations(&format!("width:{value}")).remove(0)
    }

    fn properties(width: &str) -> Arc<CustomProperties> {
        Arc::new(HashMap::from([("--w".into(), width.into())]))
    }

    #[test]
    fn remembered_outcomes_follow_map_identity_not_stale_contents() {
        let declaration = declaration("var(--w)");
        let wide = properties("20px");
        assert_eq!(
            declaration.substitute(&wide),
            Substitution::Valid("20px".into())
        );
        assert_eq!(
            declaration.substitute(&wide),
            Substitution::Valid("20px".into())
        );
        let invalid = properties("red");
        assert_eq!(declaration.substitute(&invalid), Substitution::Invalid);
        let mut shared = Arc::clone(&wide);
        Arc::make_mut(&mut shared).insert("--w".into(), "30px".into());
        assert_eq!(
            declaration.substitute(&shared),
            Substitution::Valid("30px".into())
        );
        assert_eq!(
            declaration.substitute(&Arc::new(HashMap::new())),
            Substitution::Unresolved
        );
        assert_eq!(
            declaration.substitute(&wide),
            Substitution::Valid("20px".into())
        );
    }

    #[test]
    fn an_outcome_serves_every_map_that_agrees_on_what_it_refers_to() {
        // `--w` goes through `--unit`, and `--gap` is absent until a map sets it.
        let declaration = declaration("calc(var(--w) + var(--gap, 1px))");
        let map = |entries: &[(&str, &str)]| {
            let entries = entries.iter().map(|(k, v)| ((*k).into(), (*v).into()));
            Arc::new(entries.collect::<CustomProperties>())
        };
        let base = [("--w", "var(--unit)"), ("--unit", "2px")];
        let maps = [
            map(&base),
            map(&[base[0], base[1], ("--card", "red")]),
            map(&[base[0], ("--unit", "3px")]),
            map(&[base[0], base[1], ("--gap", "5px")]),
            map(&[base[1]]),
        ];
        for properties in maps.iter().chain(&maps) {
            let fresh = parse_declarations("width:calc(var(--w) + var(--gap, 1px))").remove(0);
            assert_eq!(
                declaration.substitute(properties),
                fresh.substitute(properties)
            );
        }
        // Only the property that nothing refers to differs, so the outcome is the same one.
        let shared = |map| match declaration.substitute(map) {
            Substitution::Valid(value) => value,
            other => panic!("{other:?}"),
        };
        assert!(Rc::ptr_eq(&shared(&maps[0]), &shared(&maps[1])));
        assert!(declaration.substitution.recent.borrow().len() <= MAX_REMEMBERED);
    }

    #[test]
    fn a_dropped_map_cannot_alias_a_new_map_at_the_same_address() {
        let declaration = declaration("var(--w)");
        for width in ["1px", "2px", "3px", "4px"] {
            let map = properties(width);
            assert_eq!(
                declaration.substitute(&map),
                Substitution::Valid(width.into())
            );
        }
    }

    #[test]
    fn escaped_values_without_references_are_never_validated_as_substitutions() {
        let declaration = declaration("\\31 0px");
        assert!(!declaration.has_variable_reference());
        assert!(matches!(
            declaration.substitute(&Arc::new(HashMap::new())),
            Substitution::Valid(_)
        ));
    }
}
