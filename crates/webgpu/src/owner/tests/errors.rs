use super::*;

#[test]
fn scopes_capture_only_errors_raised_inside_them() {
    let mut gpu = Gpu::new();
    gpu.push_scope();
    gpu.push_scope();
    gpu.buffer(16, 1 | 2);
    let inner = gpu.pop_scope();
    assert_eq!(inner["type"], "validation", "{inner}");
    assert!(gpu.pop_scope().is_null());
    let (event, _) = gpu.settle(json!({"op": "popErrorScope", "device": DEVICE}));
    assert_eq!(event["name"], "OperationError");
    gpu.send(json!({"op": "reportError", "device": DEVICE, "message": "from bindings"}));
    let (event, _) = gpu.wait("uncaptured error", |event| event["event"] == "error");
    assert!(
        event["error"]["message"]
            .as_str()
            .unwrap()
            .contains("from bindings")
    );
}

#[test]
fn compilation_messages_have_utf16_positions() {
    let mut gpu = Gpu::new();
    gpu.push_scope();
    let module = gpu.create(
        "createShaderModule",
        json!({"code": "/* \u{1f600} */ fn broken( {"}),
    );
    assert_eq!(gpu.pop_scope()["type"], "validation");
    let messages = gpu.call(json!({"op": "compilationInfo", "module": module}));
    let first = &messages[0];
    assert_eq!(first["type"], "error", "{messages}");
    assert_eq!(first["lineNum"], 1);
    // The emoji is two UTF-16 units but four UTF-8 bytes.
    assert_eq!(first["offset"], 20, "{first}");
}

#[test]
fn encoder_mistakes_invalidate_the_command_buffer() {
    let mut gpu = Gpu::new();
    gpu.push_scope();
    let mut packet = Packet::default();
    // The pass is never ended.
    packet.begin("beginComputePass", json!({}), 1);
    let commands = gpu.encode(&packet);
    assert_eq!(gpu.pop_scope()["type"], "validation");
    gpu.push_scope();
    gpu.send(json!({"op": "submit", "device": DEVICE, "buffers": [commands]}));
    assert_eq!(gpu.pop_scope()["type"], "validation");
    gpu.assert_clean();
}

#[test]
fn oversized_resources_report_out_of_memory_not_a_crash() {
    let mut gpu = Gpu::new();
    gpu.send(json!({"op": "pushErrorScope", "device": DEVICE, "filter": "out-of-memory"}));
    // Within every advertised limit, far beyond one renderer's budget.
    let texture = gpu.texture([8192, 8192, 256], "rgba32float", 4);
    assert_eq!(gpu.pop_scope()["type"], "out-of-memory");
    gpu.push_scope();
    let view = gpu.id();
    gpu.send(json!({"op": "createView", "texture": texture, "id": view, "aspect": "all"}));
    assert_eq!(gpu.pop_scope()["type"], "validation");
    gpu.assert_clean();
}

#[test]
fn malformed_packets_are_protocol_errors() {
    let mut gpu = Gpu::new();
    let mut packet = Packet::default();
    packet.op("usePass", &[4.0]);
    gpu.encode(&packet);
    let (event, _) = gpu.wait("protocol event", |event| event["event"] == "protocol");
    assert!(event["message"].as_str().unwrap().contains("unknown pass"));
    gpu.send(json!({"op": "unmapBuffer", "buffer": 9999}));
    gpu.wait("protocol event", |event| event["event"] == "protocol");
    gpu.assert_clean();
}

#[test]
fn unsupported_device_requests_reject_with_the_specified_errors() {
    let mut gpu = Gpu::without_device();
    gpu.call(json!({"op": "requestAdapter", "id": ADAPTER}));
    let (event, _) = gpu.settle(json!({"op": "requestDevice", "adapter": ADAPTER, "id": 3,
        "features": ["timestamp-query"]}));
    assert_eq!(event["name"], "TypeError");
    let (event, _) = gpu.settle(json!({"op": "requestDevice", "adapter": ADAPTER, "id": 4,
        "limits": {"maxBindGroups": 1000}}));
    assert_eq!(event["name"], "OperationError");
}
