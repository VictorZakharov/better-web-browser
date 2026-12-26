//! Wire tags of the native input enumerations.

use crate::renderer_protocol::ProtocolError;
use crate::renderer_protocol::input::*;

pub(super) fn selection_direction_tag(direction: TextSelectionDirection) -> u8 {
    match direction {
        TextSelectionDirection::None => 1,
        TextSelectionDirection::Forward => 2,
        TextSelectionDirection::Backward => 3,
    }
}

pub(super) fn decode_selection_direction(tag: u8) -> Result<TextSelectionDirection, ProtocolError> {
    match tag {
        1 => Ok(TextSelectionDirection::None),
        2 => Ok(TextSelectionDirection::Forward),
        3 => Ok(TextSelectionDirection::Backward),
        _ => Err(ProtocolError::InvalidPayload("text selection direction")),
    }
}

pub(super) fn pointer_phase_tag(phase: PointerPhase) -> u8 {
    match phase {
        PointerPhase::Move => 1,
        PointerPhase::LockedMove => 6,
        PointerPhase::Leave => 5,
        PointerPhase::Down => 2,
        PointerPhase::Up => 3,
        PointerPhase::Activate => 4,
    }
}

pub(super) fn decode_pointer_phase(tag: u8) -> Result<PointerPhase, ProtocolError> {
    match tag {
        1 => Ok(PointerPhase::Move),
        6 => Ok(PointerPhase::LockedMove),
        5 => Ok(PointerPhase::Leave),
        2 => Ok(PointerPhase::Down),
        3 => Ok(PointerPhase::Up),
        4 => Ok(PointerPhase::Activate),
        _ => Err(ProtocolError::InvalidPayload("pointer phase")),
    }
}

pub(super) fn pointer_button_tag(button: PointerButton) -> u8 {
    match button {
        PointerButton::None => 0,
        PointerButton::Primary => 1,
        PointerButton::Middle => 2,
        PointerButton::Secondary => 3,
    }
}

pub(super) fn decode_pointer_button(tag: u8) -> Result<PointerButton, ProtocolError> {
    match tag {
        0 => Ok(PointerButton::None),
        1 => Ok(PointerButton::Primary),
        2 => Ok(PointerButton::Middle),
        3 => Ok(PointerButton::Secondary),
        _ => Err(ProtocolError::InvalidPayload("pointer button")),
    }
}

pub(super) fn key_phase_tag(phase: KeyPhase) -> u8 {
    match phase {
        KeyPhase::Down => 1,
        KeyPhase::Up => 2,
    }
}

pub(super) fn decode_key_phase(tag: u8) -> Result<KeyPhase, ProtocolError> {
    match tag {
        1 => Ok(KeyPhase::Down),
        2 => Ok(KeyPhase::Up),
        _ => Err(ProtocolError::InvalidPayload("keyboard phase")),
    }
}

pub(super) fn lifecycle_tag(state: DocumentLifecycle) -> u8 {
    match state {
        DocumentLifecycle::Active => 1,
        DocumentLifecycle::Hidden => 2,
        DocumentLifecycle::Frozen => 3,
    }
}

pub(super) fn decode_lifecycle(tag: u8) -> Result<DocumentLifecycle, ProtocolError> {
    match tag {
        1 => Ok(DocumentLifecycle::Active),
        2 => Ok(DocumentLifecycle::Hidden),
        3 => Ok(DocumentLifecycle::Frozen),
        _ => Err(ProtocolError::InvalidPayload("document lifecycle")),
    }
}
