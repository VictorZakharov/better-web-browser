//! The Trusted Types directives, `require-trusted-types-for` and `trusted-types`.
//! https://w3c.github.io/trusted-types/dist/spec/#integration-with-content-security-policy
use super::{PolicyContainer, has_keyword};

impl PolicyContainer {
    /// Whether text must be a trusted type before it becomes markup, script or a script URL.
    pub fn requires_trusted_types(&self) -> bool {
        self.trusted_types_requirements().next().is_some()
    }

    /// The serialized policies that require trusted types for script sinks.
    pub fn trusted_types_requirements(&self) -> impl Iterator<Item = &str> {
        self.policies
            .iter()
            .filter(|policy| {
                policy
                    .directives
                    .get("require-trusted-types-for")
                    .is_some_and(|groups| has_keyword(groups, "'script'"))
            })
            .map(|policy| policy.serialized.as_str())
    }

    /// The serialized policies that forbid creating a trusted type policy called `name`.
    /// `exists` says that the realm already has a policy with that name.
    /// https://w3c.github.io/trusted-types/dist/spec/#should-block-create-policy
    pub fn trusted_type_policy_refusals(&self, name: &str, exists: bool) -> Vec<&str> {
        self.policies
            .iter()
            .filter(|policy| {
                policy
                    .directives
                    .get("trusted-types")
                    .is_some_and(|allowed| !allows_name(allowed, name, exists))
            })
            .map(|policy| policy.serialized.as_str())
            .collect()
    }
}

fn allows_name(allowed: &[String], name: &str, exists: bool) -> bool {
    (!exists || has_keyword(allowed, "'allow-duplicates'"))
        && allowed.iter().any(|entry| entry == "*" || entry == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(policies: &[&str]) -> PolicyContainer {
        let policies: Vec<_> = policies.iter().map(|policy| policy.to_string()).collect();
        PolicyContainer::from_serialized_policies("https://page.test/", &policies).unwrap()
    }

    #[test]
    fn only_the_script_group_requires_trusted_types() {
        assert!(!container(&["script-src 'self'"]).requires_trusted_types());
        assert!(!container(&["require-trusted-types-for"]).requires_trusted_types());
        assert!(!container(&["require-trusted-types-for 'other'"]).requires_trusted_types());
        let required = container(&["img-src *", "require-trusted-types-for 'SCRIPT'"]);
        assert_eq!(
            required.trusted_types_requirements().collect::<Vec<_>>(),
            ["require-trusted-types-for 'SCRIPT'"]
        );
    }

    #[test]
    fn each_policy_limits_the_names_and_duplicates_of_trusted_type_policies() {
        for (list, name, exists, allowed) in [
            ("a b", "a", false, true),
            ("a b", "c", false, false),
            ("a b", "a", true, false),
            ("a 'allow-duplicates'", "a", true, true),
            ("*", "anything", false, true),
            ("'none'", "a", false, false),
            ("", "a", false, false),
        ] {
            let container = container(&["img-src *", &format!("trusted-types {list}")]);
            let refusals = container.trusted_type_policy_refusals(name, exists);
            assert_eq!(refusals.is_empty(), allowed, "{list}: {name} {exists}");
        }
        assert!(
            container(&["script-src 'self'"])
                .trusted_type_policy_refusals("a", true)
                .is_empty()
        );
    }
}
