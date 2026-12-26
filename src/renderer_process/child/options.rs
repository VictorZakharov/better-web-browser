//! Browser-owned child launch arguments, separate from protocol execution.
use super::{Nonce, RendererSessionId, StartupFault, media};

pub(super) struct ChildOptions {
    pub(super) nonce: Nonce,
    pub(super) session: RendererSessionId,
    pub(super) user_agent_mode: crate::branding::UserAgentMode,
    pub(super) memory_budget: crate::renderer_budget::RendererBudget,
    pub(super) test_mode: bool,
    pub(super) yielding_parser: bool,
    pub(super) fault: Option<StartupFault>,
    pub(super) media: Option<media::ChildMediaOptions>,
}

/// The child's command line, as `--name value` pairs and plain flags.
#[derive(Clone, Copy)]
pub(super) struct Arguments<'a>(pub(super) &'a [String]);

impl<'a> Arguments<'a> {
    pub(super) fn given(self, name: &str) -> bool {
        self.0.iter().any(|argument| argument == name)
    }

    pub(super) fn value(self, name: &str) -> Result<&'a String, String> {
        self.0
            .iter()
            .position(|argument| argument == name)
            .and_then(|index| self.0.get(index + 1))
            .ok_or_else(|| format!("{name} requires a value"))
    }

    fn optional<T>(
        self,
        name: &str,
        parse: impl FnOnce(&str) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        if !self.given(name) {
            return Ok(None);
        }
        parse(self.value(name)?).map(Some)
    }
}

impl ChildOptions {
    pub(super) fn parse(arguments: &[String]) -> Result<Self, String> {
        let arguments = Arguments(arguments);
        let nonce = Nonce::from_hex(arguments.value("--renderer-nonce")?)
            .map_err(|error| format!("parse renderer nonce: {error}"))?;
        let session = arguments
            .value("--renderer-session")?
            .parse::<u64>()
            .map_err(|_| "--renderer-session requires an integer".to_string())
            .and_then(|value| RendererSessionId::new(value).map_err(|error| error.to_string()))?;
        let user_agent_mode = arguments
            .optional("--renderer-user-agent", |value| {
                crate::branding::UserAgentMode::parse(value)
                    .ok_or_else(|| format!("unknown renderer User-Agent mode: {value}"))
            })?
            .unwrap_or_default();
        let fault = arguments.optional("--renderer-startup-fault", parse_fault)?;
        let memory_budget = arguments
            .optional("--renderer-memory-budget", |value| {
                crate::renderer_budget::RendererBudget::parse(value)
                    .ok_or_else(|| "unknown renderer memory budget".to_string())
            })?
            .unwrap_or_default();
        let test_mode = arguments.given("--renderer-test-mode");
        Ok(Self {
            nonce,
            session,
            user_agent_mode,
            memory_budget,
            test_mode,
            yielding_parser: test_mode && arguments.given("--renderer-yielding-parser"),
            fault,
            media: media::ChildMediaOptions::parse(arguments)?,
        })
    }
}

fn parse_fault(fault: &str) -> Result<StartupFault, String> {
    match fault {
        "silent" => Ok(StartupFault::Silent),
        "wrong-nonce" => Ok(StartupFault::WrongNonce),
        "malformed" => Ok(StartupFault::MalformedFrame),
        "oversized" => Ok(StartupFault::OversizedFrame),
        "incompatible" => Ok(StartupFault::IncompatibleVersion),
        _ => Err(format!("unknown renderer startup fault: {fault}")),
    }
}
