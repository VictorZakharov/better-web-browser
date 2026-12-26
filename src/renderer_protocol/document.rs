//! Pointer-free document, viewport, and brokered-Fetch value types.

use super::ProtocolError;
use crate::limits::{
    MAX_HISTORY_STATE_BYTES, MAX_PAGE_DIAGNOSTIC_SELECTOR_BYTES, MAX_PAGE_DIAGNOSTIC_SELECTORS,
    MAX_RESPONSE_BODY_BYTES, MAX_SESSION_HISTORY_ENTRIES, MAX_URL_BYTES,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DocumentId(u64);

impl DocumentId {
    pub fn new(value: u64) -> Result<Self, ProtocolError> {
        (value != 0)
            .then_some(Self(value))
            .ok_or(ProtocolError::InvalidPayload("zero document identifier"))
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentedViewport {
    pub width: f32,
    /// `width` once a vertical scrollbar shows: lower only while none is showing yet.
    pub overflow_width: f32,
    pub height: f32,
    pub style_width: f32,
    pub dpi: u32,
    pub prefers_dark_color_scheme: bool,
    pub refresh_rate: crate::engine::rendering::RefreshRate,
}

/// HTML session-history scroll restoration is owned by each history entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollRestorationMode {
    #[default]
    Auto,
    Manual,
}

impl ScrollRestorationMode {
    pub const fn wire_tag(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::Manual => 1,
        }
    }

    pub fn from_wire_tag(tag: u8) -> Result<Self, ProtocolError> {
        match tag {
            0 => Ok(Self::Auto),
            1 => Ok(Self::Manual),
            _ => Err(ProtocolError::InvalidPayload("scroll restoration mode")),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
        }
    }
}

impl PresentedViewport {
    pub fn validate(self) -> Result<Self, ProtocolError> {
        let dimensions = [
            self.width,
            self.overflow_width,
            self.height,
            self.style_width,
        ];
        if dimensions
            .iter()
            .any(|value| !value.is_finite() || !(1.0..=32_768.0).contains(value))
            || self.overflow_width > self.width
            || !(48..=768).contains(&self.dpi)
        {
            return Err(ProtocolError::InvalidPayload("viewport"));
        }
        Ok(self)
    }
}

pub(super) const MAX_SERVICE_WORKER_CONTROLLER_BYTES: usize = 2 * MAX_URL_BYTES;

#[derive(Clone, Debug, PartialEq)]
pub struct DocumentStart {
    pub document: DocumentId,
    pub url: String,
    pub status: u16,
    pub content_type: String,
    /// Enforcing response policies already admitted by the browser's CSP parser.
    pub csp_policies: Vec<String>,
    pub diagnostic_selectors: Vec<String>,
    pub body_length: u32,
    pub history_length: u32,
    pub history_index: u32,
    pub history_state: Option<String>,
    pub scroll_restoration: ScrollRestorationMode,
    pub viewport: PresentedViewport,
    pub prefers_dark_color_scheme: bool,
    /// Browser-authoritative notification decision for this document's origin.
    pub notification_permission: super::NotificationPermission,
    /// The active service worker that controls this document, as JSON, or empty.
    pub service_worker_controller: String,
}

impl DocumentStart {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.url.is_empty() || self.url.len() > MAX_URL_BYTES {
            return Err(ProtocolError::InvalidPayload("document URL"));
        }
        if self.content_type.len() > 16 * 1024
            || self.service_worker_controller.len() > MAX_SERVICE_WORKER_CONTROLLER_BYTES
        {
            return Err(ProtocolError::InvalidPayload("document metadata"));
        }
        self.validate_lists()?;
        if self.body_length as usize > MAX_RESPONSE_BODY_BYTES {
            return Err(ProtocolError::PayloadTooLarge(self.body_length));
        }
        self.validate_history()?;
        self.viewport.validate()?;
        Ok(())
    }

    fn validate_lists(&self) -> Result<(), ProtocolError> {
        if self.csp_policies.len() > 32
            || self
                .csp_policies
                .iter()
                .any(|policy| policy.len() > 16 * 1024)
        {
            return Err(ProtocolError::InvalidPayload("document CSP"));
        }
        if self.diagnostic_selectors.len() > MAX_PAGE_DIAGNOSTIC_SELECTORS
            || self.diagnostic_selectors.iter().any(|selector| {
                selector.is_empty() || selector.len() > MAX_PAGE_DIAGNOSTIC_SELECTOR_BYTES
            })
        {
            return Err(ProtocolError::InvalidPayload(
                "document diagnostic selectors",
            ));
        }
        Ok(())
    }

    fn validate_history(&self) -> Result<(), ProtocolError> {
        if self.history_length == 0
            || self.history_length as usize > MAX_SESSION_HISTORY_ENTRIES
            || self.history_index >= self.history_length
            || self
                .history_state
                .as_ref()
                .is_some_and(|state| state.len() > MAX_HISTORY_STATE_BYTES)
        {
            return Err(ProtocolError::InvalidPayload("document history context"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferChunk {
    pub transfer_id: u64,
    pub offset: u32,
    pub bytes: Vec<u8>,
}

/// Reassembles one explicitly-sized, monotonically-offset IPC transfer.
pub struct TransferAssembler {
    transfer_id: u64,
    expected: usize,
    bytes: Vec<u8>,
}

impl TransferAssembler {
    pub fn new(transfer_id: u64, expected: usize, maximum: usize) -> Result<Self, ProtocolError> {
        if transfer_id == 0 || expected > maximum {
            return Err(ProtocolError::InvalidPayload("transfer declaration"));
        }
        Ok(Self {
            transfer_id,
            expected,
            bytes: Vec::with_capacity(expected),
        })
    }

    pub fn push(&mut self, chunk: TransferChunk) -> Result<(), ProtocolError> {
        if chunk.transfer_id != self.transfer_id || chunk.offset as usize != self.bytes.len() {
            return Err(ProtocolError::InvalidPayload("transfer offset"));
        }
        let next = self
            .bytes
            .len()
            .checked_add(chunk.bytes.len())
            .ok_or(ProtocolError::InvalidPayload("transfer length"))?;
        if next > self.expected {
            return Err(ProtocolError::InvalidPayload("transfer overflow"));
        }
        self.bytes.extend_from_slice(&chunk.bytes);
        Ok(())
    }

    pub fn finish(self, transfer_id: u64) -> Result<Vec<u8>, ProtocolError> {
        if transfer_id != self.transfer_id || self.bytes.len() != self.expected {
            return Err(ProtocolError::InvalidPayload("incomplete transfer"));
        }
        Ok(self.bytes)
    }
}

/// Reassembles an incremental transfer whose final size is declared only at completion.
pub struct StreamingTransferAssembler {
    transfer_id: u64,
    maximum: usize,
    bytes: Vec<u8>,
}

impl StreamingTransferAssembler {
    pub fn new(transfer_id: u64, maximum: usize) -> Result<Self, ProtocolError> {
        if transfer_id == 0 {
            return Err(ProtocolError::InvalidPayload("stream transfer declaration"));
        }
        Ok(Self {
            transfer_id,
            maximum,
            bytes: Vec::new(),
        })
    }

    pub fn push(&mut self, chunk: TransferChunk) -> Result<(), ProtocolError> {
        if chunk.transfer_id != self.transfer_id || chunk.offset as usize != self.bytes.len() {
            return Err(ProtocolError::InvalidPayload("stream transfer offset"));
        }
        let next = self
            .bytes
            .len()
            .checked_add(chunk.bytes.len())
            .ok_or(ProtocolError::InvalidPayload("stream transfer length"))?;
        if next > self.maximum {
            return Err(ProtocolError::InvalidPayload("stream transfer overflow"));
        }
        self.bytes.extend_from_slice(&chunk.bytes);
        Ok(())
    }

    pub fn finish(self, transfer_id: u64, total_length: usize) -> Result<Vec<u8>, ProtocolError> {
        if transfer_id != self.transfer_id
            || total_length != self.bytes.len()
            || total_length > self.maximum
        {
            return Err(ProtocolError::InvalidPayload("incomplete stream transfer"));
        }
        Ok(self.bytes)
    }
}
