//! CSS-connected fonts use the same live owners, imports and adopted sheets as
//! the cascade, rather than the resource loader's completion-order snapshot.
use super::*;

/// Which compiled rules a style set uses. The weak reference keeps the address from being given
/// to other rules, so equal identities are the same rules.
#[derive(Debug, Clone)]
pub(crate) struct RulesIdentity(std::rc::Weak<super::CompiledRules>);

impl PartialEq for RulesIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl StyleSet {
    pub(crate) fn rules_identity(&self) -> RulesIdentity {
        RulesIdentity(Rc::downgrade(&self.compiled))
    }

    pub(crate) fn document_font_faces(&self) -> Vec<crate::engine::font::WebFontFace> {
        self.compiled.font_faces.clone()
    }
}

pub(super) fn collect(
    inputs: &[Rc<SheetInput>],
    parsed: &[Rc<parsed::ParsedSheet>],
    environment: MediaEnvironment,
) -> Vec<crate::engine::font::WebFontFace> {
    let parsed_by_input = parsed
        .iter()
        .map(|sheet| (Rc::as_ptr(&sheet.input), sheet.as_ref()))
        .collect::<std::collections::HashMap<_, _>>();
    inputs
        .iter()
        .filter(|input| matches!(input.scope, RuleScope::Document | RuleScope::Shadow(_)))
        .flat_map(|input| {
            parsed_by_input.get(&Rc::as_ptr(input)).map_or_else(
                || {
                    crate::engine::css::stylesheet::font_faces::collect(
                        &input.source,
                        &input.base_url,
                        environment,
                    )
                },
                |sheet| sheet.font_faces(environment).clone(),
            )
        })
        .take(64)
        .collect()
}
