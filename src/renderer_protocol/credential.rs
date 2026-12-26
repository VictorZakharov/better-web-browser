//! Web Authentication requests. A document describes the credential it wants; the browser decides
//! which origin asked, builds the signed client data and shows the system's own prompt.
//! https://www.w3.org/TR/webauthn-3/

use super::{DocumentId, ProtocolError};
use crate::fetch::RequestClient;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

/// Bounds one encoded request or reply, including every credential identifier in its lists.
pub const MAX_CREDENTIAL_PAYLOAD_BYTES: usize = 128 * 1024;
const MAX_LISTED_CREDENTIALS: usize = 64;
const MAX_CREDENTIAL_ID_BYTES: usize = 1023;
const MAX_CHALLENGE_BYTES: usize = 16 * 1024;
const MAX_NAME_BYTES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialRequest {
    pub document: DocumentId,
    pub request_id: u64,
    pub client: RequestClient,
    pub action: CredentialAction,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "options", rename_all = "camelCase")]
pub enum CredentialAction {
    Create(Box<CredentialCreation>),
    Get(CredentialAssertion),
    /// Dismisses the prompt of an earlier request of this document, which then still replies.
    Cancel {
        target: u64,
    },
    /// Whether this computer can verify its user, for example with Windows Hello.
    PlatformVerifierAvailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CredentialCreation {
    pub challenge: Base64Bytes,
    pub rp_id: Option<String>,
    pub rp_name: String,
    pub user_id: Base64Bytes,
    pub user_name: String,
    pub user_display_name: String,
    /// COSE algorithm identifiers, the most preferred first.
    pub algorithms: Vec<i32>,
    pub exclude: Vec<CredentialDescriptor>,
    pub attachment: Attachment,
    pub resident_key: Requirement,
    pub user_verification: Requirement,
    pub attestation: Attestation,
    pub timeout_millis: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CredentialAssertion {
    pub challenge: Base64Bytes,
    pub rp_id: Option<String>,
    pub allow: Vec<CredentialDescriptor>,
    pub user_verification: Requirement,
    pub timeout_millis: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialDescriptor {
    pub id: Base64Bytes,
    pub transports: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Attachment {
    Any,
    Platform,
    CrossPlatform,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Requirement {
    Required,
    Preferred,
    Discouraged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Attestation {
    None,
    Indirect,
    Direct,
}

/// Binary fields travel as base64url text, which is also their form in the page's JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Base64Bytes(pub Vec<u8>);

impl Serialize for Base64Bytes {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&URL_SAFE_NO_PAD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for Base64Bytes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        URL_SAFE_NO_PAD
            .decode(text)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialUpdate {
    pub document: DocumentId,
    pub request_id: u64,
    pub result: Result<CredentialValue, CredentialError>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum CredentialValue {
    Created {
        id: Base64Bytes,
        client_data: Base64Bytes,
        attestation_object: Base64Bytes,
        authenticator_data: Base64Bytes,
        transports: Vec<String>,
        attachment: Option<Attachment>,
        /// Whether the credential can be found without its identifier, when Windows says.
        discoverable: Option<bool>,
    },
    Asserted {
        id: Base64Bytes,
        client_data: Base64Bytes,
        authenticator_data: Base64Bytes,
        signature: Base64Bytes,
        user_handle: Option<Base64Bytes>,
        attachment: Option<Attachment>,
    },
    PlatformVerifier {
        available: bool,
    },
}

/// The DOMException a failed request reports. Which step failed stays private to the browser
/// wherever the specification asks for a plain NotAllowedError.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CredentialError {
    NotAllowed,
    Security,
    InvalidState,
    NotSupported,
    Constraint,
    Unknown,
}

impl CredentialRequest {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        let valid = self.request_id != 0
            && match &self.action {
                CredentialAction::Create(options) => options.is_bounded(),
                CredentialAction::Get(options) => {
                    challenge_is_bounded(&options.challenge)
                        && rp_id_is_bounded(&options.rp_id)
                        && list_is_bounded(&options.allow)
                }
                CredentialAction::Cancel { target } => *target != 0,
                CredentialAction::PlatformVerifierAvailable => true,
            };
        valid
            .then_some(())
            .ok_or(ProtocolError::InvalidPayload("credential request"))
    }
}

impl CredentialCreation {
    fn is_bounded(&self) -> bool {
        challenge_is_bounded(&self.challenge)
            && rp_id_is_bounded(&self.rp_id)
            && (1..=64).contains(&self.user_id.0.len())
            && [&self.rp_name, &self.user_name, &self.user_display_name]
                .into_iter()
                .all(|name| name.len() <= MAX_NAME_BYTES)
            && (1..=64).contains(&self.algorithms.len())
            && list_is_bounded(&self.exclude)
    }
}

fn challenge_is_bounded(challenge: &Base64Bytes) -> bool {
    challenge.0.len() <= MAX_CHALLENGE_BYTES
}

fn rp_id_is_bounded(rp_id: &Option<String>) -> bool {
    rp_id
        .as_ref()
        .is_none_or(|id| (1..=253).contains(&id.len()))
}

fn list_is_bounded(list: &[CredentialDescriptor]) -> bool {
    list.len() <= MAX_LISTED_CREDENTIALS
        && list.iter().all(|entry| {
            (1..=MAX_CREDENTIAL_ID_BYTES).contains(&entry.id.0.len())
                && entry.transports.len() <= 16
                && entry.transports.iter().all(|name| name.len() <= 32)
        })
}

impl CredentialUpdate {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.request_id == 0 {
            return Err(ProtocolError::InvalidPayload(
                "credential update identifier",
            ));
        }
        Ok(())
    }
}
