use super::*;
use crate::storage::{StorageAreaKind, StorageEntry, StorageMutation, StorageOperation};
use std::io::Cursor;

mod broadcast_channel;
mod geolocation;
mod input;
mod media_capture;
mod media_devices;
mod permission;
mod rendering_cadence;
mod state;

fn session() -> RendererSessionId {
    RendererSessionId::new(7).unwrap()
}

fn encoded_browser(message: &BrowserMessage) -> Vec<u8> {
    let mut writer = FrameWriter::new(Vec::new(), session());
    writer.send_browser(message).unwrap();
    writer.into_inner()
}

fn encoded_renderer(message: &RendererMessage) -> Vec<u8> {
    let mut writer = FrameWriter::new(Vec::new(), session());
    writer.send_renderer(message).unwrap();
    writer.into_inner()
}

#[test]
fn browser_messages_round_trip() {
    let messages = [
        BrowserMessage::Hello {
            nonce: Nonce::new([0x5a; 32]),
            context: BrowsingContextId::new(9).unwrap(),
            limits: RendererLimits::default(),
        },
        BrowserMessage::Ping(42),
        BrowserMessage::Shutdown,
        BrowserMessage::ProtocolFailure("bad frame".into()),
        BrowserMessage::Test(TestCommand::InternalError),
        BrowserMessage::Test(TestCommand::NativeDiagnostics),
        BrowserMessage::Test(TestCommand::DocumentError),
        BrowserMessage::Test(TestCommand::Crash),
        BrowserMessage::Test(TestCommand::AccessViolation),
        BrowserMessage::Test(TestCommand::OutOfMemory),
        BrowserMessage::Test(TestCommand::StackOverflow),
        BrowserMessage::Test(TestCommand::Hang),
        BrowserMessage::Test(TestCommand::DelayCommandRead { millis: 250 }),
        BrowserMessage::Test(TestCommand::Padding { bytes: 32 }),
        BrowserMessage::Test(TestCommand::WriteMalformedFrame),
        BrowserMessage::Test(TestCommand::ProbeRestrictions {
            loopback_port: 8080,
        }),
    ];
    let mut bytes = Vec::new();
    let mut writer = FrameWriter::new(&mut bytes, session());
    for message in &messages {
        writer.send_browser(message).unwrap();
    }
    let mut reader = FrameReader::new(Cursor::new(bytes), session());
    for expected in messages {
        assert_eq!(reader.read_browser().unwrap(), expected);
    }
}

#[test]
fn renderer_messages_round_trip() {
    let report = RestrictionReport {
        child_launch_denied: true,
        loopback_denied: true,
        internet_denied: true,
        child_error: 5,
        loopback_error: 10_013,
        internet_error: 10_013,
    };
    let messages = [
        RendererMessage::Ready {
            nonce: Nonce::new([0xa5; 32]),
            context: BrowsingContextId::new(9).unwrap(),
            containment: ContainmentReport {
                app_container: true,
                no_console_window: true,
                minimal_environment: true,
            },
        },
        RendererMessage::Pong(9),
        RendererMessage::Diagnostic(RendererDiagnostic::new(1, "ready").unwrap()),
        RendererMessage::Restrictions(report),
        RendererMessage::ShutdownComplete,
    ];
    let mut bytes = Vec::new();
    let mut writer = FrameWriter::new(&mut bytes, session());
    for message in &messages {
        writer.send_renderer(message).unwrap();
    }
    let mut reader = FrameReader::new(Cursor::new(bytes), session());
    for expected in messages {
        assert_eq!(reader.read_renderer().unwrap(), expected);
    }
}

#[test]
fn meta_csp_policy_mutations_round_trip_and_reject_oversized_values() {
    let mutation = PolicyMutation {
        document: DocumentId::new(11).unwrap(),
        client_id: 0,
        serialized: "default-src 'none'; img-src https://cdn.test".into(),
    };
    let message = RendererMessage::PolicyMutation(mutation.clone());
    assert_eq!(
        FrameReader::new(Cursor::new(encoded_renderer(&message)), session())
            .read_renderer()
            .unwrap(),
        message
    );
    let oversized = RendererMessage::PolicyMutation(PolicyMutation {
        serialized: "x".repeat(16 * 1024 + 1),
        ..mutation
    });
    assert!(
        FrameWriter::new(Vec::new(), session())
            .send_renderer(&oversized)
            .is_err()
    );
}

#[test]
fn pointer_cursor_results_round_trip_and_reject_invalid_fields() {
    let document = DocumentId::new(11).unwrap();
    for cursor in [PointerCursor::Default, PointerCursor::Pointer] {
        let message = RendererMessage::PointerCursor(PointerCursorResult {
            document,
            sequence: 27,
            cursor,
        });
        let decoded = FrameReader::new(Cursor::new(encoded_renderer(&message)), session())
            .read_renderer()
            .unwrap();
        assert_eq!(decoded, message);
    }

    let valid = RendererMessage::PointerCursor(PointerCursorResult {
        document,
        sequence: 27,
        cursor: PointerCursor::Pointer,
    });
    let mut zero_sequence = encoded_renderer(&valid);
    zero_sequence[HEADER_LENGTH + 8..HEADER_LENGTH + 16].fill(0);
    assert!(matches!(
        FrameReader::new(Cursor::new(zero_sequence), session()).read_renderer(),
        Err(ProtocolError::InvalidPayload("pointer cursor sequence"))
    ));

    let mut invalid_cursor = encoded_renderer(&valid);
    invalid_cursor[HEADER_LENGTH + 16] = 3;
    assert!(matches!(
        FrameReader::new(Cursor::new(invalid_cursor), session()).read_renderer(),
        Err(ProtocolError::InvalidPayload("pointer cursor"))
    ));
}

#[test]
fn scroll_completion_round_trips_and_rejects_zero_sequence() {
    let message = RendererMessage::ScrollCompleted {
        document: DocumentId::new(11).unwrap(),
        sequence: 27,
    };
    let decoded = FrameReader::new(Cursor::new(encoded_renderer(&message)), session())
        .read_renderer()
        .unwrap();
    assert_eq!(decoded, message);

    let mut zero_sequence = encoded_renderer(&message);
    zero_sequence[HEADER_LENGTH + 8..HEADER_LENGTH + 16].fill(0);
    assert!(matches!(
        FrameReader::new(Cursor::new(zero_sequence), session()).read_renderer(),
        Err(ProtocolError::InvalidPayload("scroll completion sequence"))
    ));
}

#[test]
fn document_start_diagnostic_selectors_round_trip_and_are_bounded() {
    let start = DocumentStart {
        document: DocumentId::new(11).unwrap(),
        url: "https://example.test/".into(),
        status: 200,
        content_type: "text/html".into(),
        csp_policies: vec!["script-src 'self'".into()],
        diagnostic_selectors: vec!["#main".into(), ".content".into()],
        body_length: 10,
        history_length: 1,
        history_index: 0,
        history_state: Some("{\"t\":\"null\"}".into()),
        scroll_restoration: ScrollRestorationMode::Manual,
        viewport: PresentedViewport {
            width: 800.0,
            overflow_width: 800.0,
            height: 600.0,
            style_width: 800.0,
            dpi: 96,
            prefers_dark_color_scheme: true,
            refresh_rate: Default::default(),
        },
        prefers_dark_color_scheme: true,
        notification_permission: NotificationPermission::Granted,
        service_worker_controller: "{\"id\":3}".into(),
    };
    let message = BrowserMessage::BeginDocument(start.clone());
    let decoded = FrameReader::new(Cursor::new(encoded_browser(&message)), session())
        .read_browser()
        .unwrap();
    assert_eq!(decoded, message);

    let mut oversized = start;
    let mut streaming = oversized.clone();
    streaming.body_length = 0;
    let message = BrowserMessage::BeginStreamingDocument(streaming.clone());
    assert_eq!(
        FrameReader::new(Cursor::new(encoded_browser(&message)), session())
            .read_browser()
            .unwrap(),
        message
    );
    let message = BrowserMessage::AbortDocument {
        document: streaming.document,
        message: "response interrupted".into(),
    };
    assert_eq!(
        FrameReader::new(Cursor::new(encoded_browser(&message)), session())
            .read_browser()
            .unwrap(),
        message
    );
    let mut writer = FrameWriter::new(Vec::new(), session());
    streaming.body_length = 1;
    assert!(
        writer
            .send_browser(&BrowserMessage::BeginStreamingDocument(streaming))
            .is_err()
    );
    let message = BrowserMessage::AbortDocument {
        document: oversized.document,
        message: "x".repeat(16 * 1024 + 1),
    };
    assert!(writer.send_browser(&message).is_err());
    oversized.diagnostic_selectors =
        vec!["*".into(); crate::limits::MAX_PAGE_DIAGNOSTIC_SELECTORS + 1];
    let mut writer = FrameWriter::new(Vec::new(), session());
    assert!(matches!(
        writer.send_browser(&BrowserMessage::BeginDocument(oversized)),
        Err(ProtocolError::InvalidPayload(
            "document diagnostic selectors"
        ))
    ));
}

#[test]
fn document_clock_messages_round_trip() {
    let document = DocumentId::new(11).unwrap();
    let browser = BrowserMessage::AdvanceTime {
        document,
        elapsed_micros: 12_345,
        max_callbacks: 1,
    };
    let mut reader = FrameReader::new(Cursor::new(encoded_browser(&browser)), session());
    assert_eq!(reader.read_browser().unwrap(), browser);

    for expected in [
        RendererMessage::RuntimeUpdate(Box::new(RendererRuntimeUpdate {
            document,
            clock_advanced: true,
            runtime: RuntimeReport {
                scripts_executed: 2,
                console: vec!["clock advanced".into()],
                runtime_active: true,
                ..RuntimeReport::default()
            },
            load: PageLoadReport {
                script_micros: 91,
                ..PageLoadReport::default()
            },
            next_timer_micros: Some(7_500),
        })),
        RendererMessage::RuntimeUpdate(Box::new(RendererRuntimeUpdate {
            document,
            clock_advanced: false,
            runtime: RuntimeReport::default(),
            load: PageLoadReport::default(),
            next_timer_micros: None,
        })),
    ] {
        let mut reader = FrameReader::new(Cursor::new(encoded_renderer(&expected)), session());
        assert_eq!(reader.read_renderer().unwrap(), expected);
    }
}

#[test]
fn nonce_hex_round_trips_without_debug_disclosure() {
    let nonce = Nonce::new([0xab; 32]);
    assert_eq!(Nonce::from_hex(&nonce.to_hex()).unwrap(), nonce);
    assert_eq!(format!("{nonce:?}"), "Nonce([redacted])");
}

#[test]
fn rejects_oversized_payload_before_allocation() {
    let mut bytes = encoded_browser(&BrowserMessage::Shutdown);
    bytes[12..16].copy_from_slice(&((MAX_CONTROL_PAYLOAD + 1) as u32).to_le_bytes());
    let error = FrameReader::new(Cursor::new(bytes), session())
        .read_browser()
        .unwrap_err();
    assert!(matches!(error, ProtocolError::PayloadTooLarge(_)));
}

#[test]
fn rejects_stale_session_before_reading_payload() {
    let mut bytes = encoded_browser(&BrowserMessage::Ping(1));
    bytes[16..24].copy_from_slice(&99_u64.to_le_bytes());
    let error = FrameReader::new(Cursor::new(bytes), session())
        .read_browser()
        .unwrap_err();
    assert!(matches!(error, ProtocolError::WrongSession { .. }));
}

#[test]
fn rejects_non_monotonic_sequence() {
    let mut bytes = encoded_browser(&BrowserMessage::Ping(1));
    bytes[24..32].copy_from_slice(&2_u64.to_le_bytes());
    let error = FrameReader::new(Cursor::new(bytes), session())
        .read_browser()
        .unwrap_err();
    assert!(matches!(error, ProtocolError::WrongSequence { .. }));
}

#[test]
fn rejects_incompatible_version_and_reserved_flags() {
    for major in [PROTOCOL_MAJOR - 1, PROTOCOL_MAJOR + 1] {
        let mut version = encoded_browser(&BrowserMessage::Shutdown);
        version[4..6].copy_from_slice(&major.to_le_bytes());
        assert!(matches!(
            FrameReader::new(Cursor::new(version), session()).read_browser(),
            Err(ProtocolError::IncompatibleVersion { .. })
        ));
    }

    let mut flags = encoded_browser(&BrowserMessage::Shutdown);
    flags[10..12].copy_from_slice(&1_u16.to_le_bytes());
    assert!(matches!(
        FrameReader::new(Cursor::new(flags), session()).read_browser(),
        Err(ProtocolError::ReservedFlags(1))
    ));
}

#[test]
fn rejects_messages_from_the_wrong_direction() {
    let bytes = encoded_browser(&BrowserMessage::Ping(1));
    let error = FrameReader::new(Cursor::new(bytes), session())
        .read_renderer()
        .unwrap_err();
    assert!(matches!(error, ProtocolError::UnexpectedMessage(3)));
}

#[test]
fn wake_lock_frames_round_trip_and_reject_the_wrong_direction() {
    let document = DocumentId::new(42).unwrap();
    let request = RendererMessage::WakeLockRequest(WakeLockRequest {
        document,
        request_id: 7,
        client: crate::fetch::RequestClient::default(),
        action: WakeLockAction::Acquire,
    });
    let update = BrowserMessage::WakeLockUpdate(WakeLockUpdate {
        document,
        request_id: 7,
        disposition: WakeLockDisposition::Granted,
    });
    let request_frame = encoded_renderer(&request);
    let update_frame = encoded_browser(&update);
    assert_eq!(
        FrameReader::new(Cursor::new(request_frame.clone()), session())
            .read_renderer()
            .unwrap(),
        request
    );
    assert_eq!(
        FrameReader::new(Cursor::new(update_frame.clone()), session())
            .read_browser()
            .unwrap(),
        update
    );
    assert!(matches!(
        FrameReader::new(Cursor::new(request_frame), session()).read_browser(),
        Err(ProtocolError::UnexpectedMessage(0x0210))
    ));
    assert!(matches!(
        FrameReader::new(Cursor::new(update_frame), session()).read_renderer(),
        Err(ProtocolError::UnexpectedMessage(0x0211))
    ));
}

#[test]
fn rejects_invalid_boolean_and_utf8_payloads() {
    let mut ready = Vec::new();
    let mut writer = FrameWriter::new(&mut ready, session());
    writer
        .send_renderer(&RendererMessage::Ready {
            nonce: Nonce::new([1; 32]),
            context: BrowsingContextId::new(1).unwrap(),
            containment: ContainmentReport {
                app_container: true,
                no_console_window: true,
                minimal_environment: true,
            },
        })
        .unwrap();
    ready[HEADER_LENGTH + 40] = 2;
    assert!(matches!(
        FrameReader::new(Cursor::new(ready), session()).read_renderer(),
        Err(ProtocolError::InvalidPayload("boolean"))
    ));

    let mut advanced = encoded_renderer(&RendererMessage::RuntimeUpdate(Box::new(
        RendererRuntimeUpdate {
            document: DocumentId::new(1).unwrap(),
            clock_advanced: false,
            runtime: RuntimeReport::default(),
            load: PageLoadReport::default(),
            next_timer_micros: Some(10),
        },
    )));
    let timer_presence = advanced.len() - 9;
    advanced[timer_presence] = 2;
    assert!(matches!(
        FrameReader::new(Cursor::new(advanced), session()).read_renderer(),
        Err(ProtocolError::InvalidPayload("wire boolean"))
    ));

    let mut text = encoded_browser(&BrowserMessage::ProtocolFailure("ok".into()));
    text[HEADER_LENGTH] = 0xff;
    assert!(matches!(
        FrameReader::new(Cursor::new(text), session()).read_browser(),
        Err(ProtocolError::InvalidUtf8)
    ));
}

#[test]
fn rejects_limits_above_the_protocol_contract() {
    let mut bytes = encoded_browser(&BrowserMessage::Hello {
        nonce: Nonce::new([1; 32]),
        context: BrowsingContextId::new(1).unwrap(),
        limits: RendererLimits::default(),
    });
    bytes[HEADER_LENGTH + 44..HEADER_LENGTH + 48]
        .copy_from_slice(&((MAX_FRAME_PAYLOAD + 1) as u32).to_le_bytes());

    assert!(matches!(
        FrameReader::new(Cursor::new(bytes), session()).read_browser(),
        Err(ProtocolError::InvalidPayload("renderer limits"))
    ));
}
