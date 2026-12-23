use super::*;

#[test]
fn destroying_a_device_resolves_lost_once_and_settles_pending_work() {
    let mut gpu = Gpu::new();
    let buffer = gpu.buffer(16, 1 | 8);
    gpu.send(json!({"op": "workDone", "device": DEVICE, "request": 7}));
    gpu.send(json!({"op": "destroyDevice", "device": DEVICE}));
    let (event, _) = gpu.wait("lost", |event| event["event"] == "lost");
    assert_eq!(event["reason"], "destroyed");
    gpu.wait("pending completion", |event| event["request"] == 7);
    let (event, _) = gpu.settle(
        json!({"op": "mapBuffer", "device": DEVICE, "buffer": buffer,
        "mode": 1, "offset": 0, "size": 16}),
    );
    assert_eq!(event["event"], "reject");
    // Errors on a lost device are never delivered.
    gpu.buffer(16, 1 | 2);
    assert!(gpu.pop_scope_after_loss().is_null());
    assert!(gpu.seen.is_empty(), "{:?}", gpu.seen);
}

impl Gpu {
    fn pop_scope_after_loss(&mut self) -> Value {
        self.push_scope();
        self.pop_scope()
    }
}

#[test]
fn destroying_a_buffer_cancels_its_mapping_and_later_submissions() {
    let mut gpu = Gpu::new();
    let buffer = gpu.buffer(16, 1 | 8);
    let source = gpu.buffer(16, 4);
    let mut packet = Packet::default();
    packet.op(
        "copyBufferToBuffer",
        &[source as f64, 0.0, buffer as f64, 0.0, 16.0],
    );
    let commands = gpu.encode(&packet);
    gpu.send(json!({"op": "destroy", "id": buffer}));
    gpu.push_scope();
    gpu.send(json!({"op": "submit", "device": DEVICE, "buffers": [commands]}));
    assert_eq!(gpu.pop_scope()["type"], "validation");
    gpu.assert_clean();
}

#[test]
fn realms_are_independent_and_teardown_returns_storage() {
    let mut first = Gpu::new();
    let mut second = Gpu::new();
    first.send(json!({"op": "destroyDevice", "device": DEVICE}));
    first.wait("lost", |event| event["event"] == "lost");
    second.assert_clean();
    let before = WebGpu::process_storage_bytes();
    const SIZE: u64 = 8 * 1024 * 1024;
    second.buffer(SIZE, 8);
    second.assert_clean();
    assert!(WebGpu::process_storage_bytes() >= SIZE);
    second.host.clear();
    let start = Instant::now();
    while WebGpu::process_storage_bytes() > before {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!second.host.active());
}

#[test]
fn a_realm_can_stop_with_unfinished_work() {
    for _ in 0..3 {
        let mut gpu = Gpu::new();
        let buffer = gpu.buffer(1024, 1 | 8);
        gpu.send(
            json!({"op": "mapBuffer", "device": DEVICE, "buffer": buffer, "mode": 1,
            "offset": 0, "size": 1024, "request": 5}),
        );
        drop(gpu);
    }
}
