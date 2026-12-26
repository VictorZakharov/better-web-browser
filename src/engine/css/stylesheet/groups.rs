//! What a block's prelude makes of its contents. The style cascade, keyframes and font faces
//! share these conditions, so a group is active for all of them or for none.
use super::*;

pub(super) enum Group<'a> {
    /// `@media` or `@supports`, and whether its condition holds.
    Conditional(bool),
    /// `@layer` with a possibly empty name.
    Layer(&'a str),
    /// `@scope` with its boundaries.
    Scope(&'a str),
    Style,
    /// An at-rule that is not a group, or an unknown one.
    Other,
}

impl<'a> Group<'a> {
    pub(super) fn of(prelude: &'a str, environment: MediaEnvironment) -> Self {
        if at_rule_prelude(prelude, "media").is_some() {
            Self::Conditional(media::media_matches_for_environment(prelude, environment))
        } else if at_rule_prelude(prelude, "supports").is_some() {
            Self::Conditional(supports::supports_matches(prelude))
        } else if let Some(name) = layer_prelude(prelude) {
            Self::Layer(name)
        } else if let Some(boundaries) = at_rule_prelude(prelude, "scope") {
            Self::Scope(boundaries)
        } else if prelude.starts_with('@') {
            Self::Other
        } else {
            Self::Style
        }
    }
}

/// The path of a `@layer` block, or `None` for an invalid name.
pub(super) fn layer_path(
    parent: &[LayerSegment],
    name: &str,
    next_anonymous: &mut u64,
) -> Option<LayerPath> {
    let mut path = parent.to_vec();
    if name.is_empty() {
        path.push(LayerSegment::Anonymous(*next_anonymous));
        *next_anonymous = next_anonymous.saturating_add(1);
    } else {
        path.extend(parse_layer_name(name)?);
    }
    Some(path)
}

/// The paths that a `@layer` statement declares; none for any other statement.
pub(super) fn declared_layers(
    parent: &[LayerSegment],
    statement: &str,
) -> impl Iterator<Item = LayerPath> {
    let names = parse_layer_statement(statement).unwrap_or_default();
    names.into_iter().map(|name| {
        let mut path = parent.to_vec();
        path.extend(name);
        path
    })
}
