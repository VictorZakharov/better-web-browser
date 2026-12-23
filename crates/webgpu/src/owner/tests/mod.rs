//! End-to-end checks through the realm-facing handle, on the software adapter.
//!
//! Each test posts the same messages the JavaScript bindings send and checks
//! real results: mapped bytes, pixels, promise order and error classes.
use crate::{Event, WebGpu};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

mod canvas;
mod compute;
mod errors;
mod fxc;
mod lifecycle;
mod render;

const ADAPTER: u64 = 1;
const DEVICE: u64 = 2;

struct Gpu {
    host: WebGpu,
    next: u64,
    /// Events already drained while waiting for another one.
    seen: Vec<(Value, Option<Vec<u8>>)>,
}

/// Packet builder mirroring the JavaScript command recorder.
#[derive(Default)]
struct Packet {
    words: Vec<f64>,
    strings: Vec<String>,
}

impl Packet {
    fn op(&mut self, name: &str, arguments: &[f64]) -> &mut Self {
        let table: Value = serde_json::from_str(crate::OPERATIONS).unwrap();
        self.words
            .push(table[name].as_f64().unwrap_or_else(|| panic!("{name}")));
        self.words.extend_from_slice(arguments);
        self
    }

    fn begin(&mut self, name: &str, desc: Value, pass: u32) -> &mut Self {
        self.strings.push(desc.to_string());
        let index = self.strings.len() as f64 - 1.0;
        self.op(name, &[index]).op("usePass", &[f64::from(pass)])
    }

    fn bytes(&self) -> Vec<u8> {
        self.words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect()
    }
}

impl Gpu {
    fn without_device() -> Self {
        crate::select_software_for_tests();
        Self {
            host: WebGpu::default(),
            next: 100,
            seen: Vec::new(),
        }
    }

    fn new() -> Self {
        let mut gpu = Self::without_device();
        let adapter = gpu.call(json!({"op": "requestAdapter", "id": ADAPTER}));
        assert!(adapter["limits"].is_object(), "{adapter}");
        gpu.call(json!({"op": "requestDevice", "adapter": ADAPTER, "id": DEVICE}));
        gpu
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn send(&mut self, message: Value) {
        self.send_with(message, Vec::new());
    }

    fn send_with(&mut self, message: Value, bytes: Vec<u8>) {
        // The bindings write the operation first, and the host reads it there.
        let mut fields = message.as_object().unwrap().clone();
        let op = fields.remove("op").unwrap();
        let rest = Value::Object(fields).to_string();
        let comma = if rest == "{}" { "" } else { "," };
        self.host
            .post(format!("{{\"op\":{op}{comma}{}", &rest[1..]), bytes);
    }

    fn wait(&mut self, what: &str, matches: impl Fn(&Value) -> bool) -> (Value, Option<Vec<u8>>) {
        let start = Instant::now();
        loop {
            self.seen.extend(
                self.host
                    .drain()
                    .into_iter()
                    .map(|event: Event| (serde_json::from_str(&event.json).unwrap(), event.bytes)),
            );
            if let Some(index) = self.seen.iter().position(|(event, _)| matches(event)) {
                return self.seen.remove(index);
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "no {what}: {:?}",
                self.seen
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn settle(&mut self, mut message: Value) -> (Value, Option<Vec<u8>>) {
        let request = self.id();
        message["request"] = request.into();
        let what = message.to_string();
        self.send(message);
        self.wait(&what, |event| event["request"] == request)
    }

    fn call(&mut self, message: Value) -> Value {
        let (event, _) = self.settle(message);
        assert_eq!(event["event"], "resolve", "{event}");
        event["value"].clone()
    }

    fn push_scope(&mut self) {
        self.send(json!({"op": "pushErrorScope", "device": DEVICE, "filter": "validation"}));
    }

    fn pop_scope(&mut self) -> Value {
        self.call(json!({"op": "popErrorScope", "device": DEVICE}))
    }

    /// Fail on any error or protocol event the test did not consume.
    fn assert_clean(&mut self) {
        self.call(json!({"op": "workDone", "device": DEVICE}));
        self.seen.retain(|(event, _)| event["event"] != "resolve");
        assert!(self.seen.is_empty(), "{:?}", self.seen);
    }

    fn create(&mut self, op: &str, mut desc: Value) -> u64 {
        let id = self.id();
        desc["op"] = op.into();
        desc["device"] = DEVICE.into();
        desc["id"] = id.into();
        self.send(desc);
        id
    }

    fn buffer(&mut self, size: u64, usage: u32) -> u64 {
        self.create("createBuffer", json!({"size": size, "usage": usage}))
    }

    fn texture(&mut self, size: [u32; 3], format: &str, usage: u32) -> u64 {
        self.create(
            "createTexture",
            json!({"size": size, "format": format, "usage": usage, "dimension": "2d"}),
        )
    }

    fn encode(&mut self, packet: &Packet) -> u64 {
        let id = self.id();
        self.send_with(
            json!({"op": "encodeCommands", "device": DEVICE, "id": id, "strings": packet.strings}),
            packet.bytes(),
        );
        id
    }

    fn submit(&mut self, packet: &Packet) {
        let commands = self.encode(packet);
        self.send(json!({"op": "submit", "device": DEVICE, "buffers": [commands]}));
    }

    fn read(&mut self, buffer: u64, size: u64) -> Vec<u8> {
        let (event, bytes) = self.settle(json!({"op": "mapBuffer", "device": DEVICE,
            "buffer": buffer, "mode": 1, "offset": 0, "size": size}));
        assert_eq!(event["event"], "resolve", "{event}");
        self.send(json!({"op": "unmapBuffer", "buffer": buffer}));
        bytes.unwrap()
    }

    /// Copy one mip level of an uncompressed 4-byte texture to tight rows.
    fn read_texture(&mut self, texture: u64, width: u32, height: u32) -> Vec<u8> {
        let stride = (width * 4).next_multiple_of(256);
        let size = u64::from(stride * height);
        let staging = self.buffer(size, 1 | 8);
        let mut packet = Packet::default();
        let nan = f64::NAN;
        packet.op(
            "copyTextureToBuffer",
            &[
                staging as f64,
                0.0,
                f64::from(stride),
                nan,
                texture as f64,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                f64::from(width),
                f64::from(height),
                1.0,
            ],
        );
        self.submit(&packet);
        self.read(staging, size)
            .chunks(stride as usize)
            .flat_map(|row| row[..width as usize * 4].to_vec())
            .collect()
    }
}
