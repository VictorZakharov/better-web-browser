//! What the realm's Content Security Policy says about Trusted Types.
use super::*;
use crate::fetch::csp::PolicyContainer;

impl HostBridge {
    /// Reads the realm's policy and document or worker URL.
    fn with_policy<T>(&self, read: impl FnOnce(&PolicyContainer, &str) -> T) -> Option<T> {
        Some(match self {
            Self::Document(host) => {
                let host = host.upgrade()?;
                let host = host.borrow();
                read(&host.policy, &host.document_url)
            }
            Self::Worker(host) => {
                let host = host.upgrade()?;
                let host = host.borrow();
                read(&host.policy, &host.source_url)
            }
        })
    }

    /// Whether V8 may compile every string without asking `trusted_types::check_generated_code`.
    pub(in super::super) fn compiles_any_string(&self) -> Option<bool> {
        let requires = self.with_policy(|policy, _| policy.requires_trusted_types())?;
        Some(self.code_generation_allowed()? && !requires)
    }

    pub(super) fn trusted_types_answer(
        &self,
        operation: &str,
        arguments: &[JsValue],
    ) -> JsResult<JsValue> {
        self.with_policy(|policy, url| {
            let refusals = match operation {
                "trustedTypesRequired" => return JsValue::from(policy.requires_trusted_types()),
                "trustedTypeRequirements" => policy.trusted_types_requirements().collect(),
                _ => {
                    let name = match arguments.get(1) {
                        Some(JsValue::String(name)) => name.clone(),
                        _ => String::new(),
                    };
                    let exists = matches!(arguments.get(2), Some(JsValue::Boolean(true)));
                    policy.trusted_type_policy_refusals(&name, exists)
                }
            };
            let answer = serde_json::json!({ "documentUrl": url, "policies": refusals });
            JsValue::String(answer.to_string())
        })
        .ok_or_else(inactive_host)
    }
}
