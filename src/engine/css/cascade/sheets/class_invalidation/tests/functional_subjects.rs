//! Subjects named only inside `:is()` or `:where()`, and `*` below a compound that names one.
use super::*;

#[test]
fn a_root_change_reaches_only_what_the_alternatives_or_the_scope_name() {
    for css in [
        ".open :is(.foo:not(#x), #touch){color:red}",
        ".open :where(aside, :is(.none, #touch)){color:red}",
        ".open :is(main .foo, aside){color:red}",
        ".open .foo *{color:red}",
        ".open :is(.foo:not(#x), #touch) *{color:red}",
        ".open aside > *{color:red}",
    ] {
        let stats = change_class(&page(css, "closed"), "open");
        assert_eq!(stats.invalidation_fallbacks, Default::default(), "{css}");
        assert!(stats.changed_styles > 0, "{css}: {stats:?}");
        assert!(
            stats.recomputed_styles < stats.total_styles / 2,
            "{css}: {stats:?}"
        );
    }
}

#[test]
fn an_alternative_that_any_element_matches_keeps_the_whole_subtree() {
    for css in [
        ".open :is(.foo, :not(.bar)){color:red}",
        ".open :is(.foo, *){color:red}",
        ".open :not(.foo){color:red}",
        ".open :is(.foo, [title]) *{color:red}",
    ] {
        let stats = change_class(&page(css, "closed"), "open");
        assert_eq!(stats.invalidation_fallbacks.keyless_descendant, 1, "{css}");
    }
}
