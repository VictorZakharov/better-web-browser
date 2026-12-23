use super::*;
use crate::{Export, Snapshot};

const CANVAS: u64 = 50;

fn configure(gpu: &mut Gpu, extra: Value) {
    let mut desc = json!({"op": "configureCanvas", "canvas": CANVAS, "device": DEVICE,
        "width": 8, "height": 4, "format": "bgra8unorm", "usage": 16 | 1});
    for (name, value) in extra.as_object().unwrap() {
        desc[name] = value.clone();
    }
    gpu.send(desc);
}

fn current(gpu: &mut Gpu) -> u64 {
    let id = gpu.id();
    gpu.send(json!({"op": "currentTexture", "canvas": CANVAS, "id": id}));
    id
}

fn clear(gpu: &mut Gpu, texture: u64, color: [f64; 4]) {
    let mut packet = Packet::default();
    packet
        .begin(
            "beginRenderPass",
            json!({"colorAttachments": [{"view": texture, "loadOp": "clear", "storeOp": "store",
                "clearValue": color}]}),
            1,
        )
        .op("end", &[]);
    gpu.submit(&packet);
}

fn present(gpu: &mut Gpu) {
    gpu.send(json!({"op": "presentCanvas", "canvas": CANVAS}));
}

fn frame(gpu: &Gpu, matches: impl Fn(&Export) -> bool) -> Export {
    let start = Instant::now();
    loop {
        let export = gpu.host.frame(CANVAS);
        if matches(&export) {
            return export;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{export:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn solid(color: [u8; 4]) -> Option<Snapshot> {
    Some(Snapshot {
        width: 8,
        height: 4,
        pixels: color.repeat(32),
    })
}

#[test]
fn presented_frames_become_distinct_compositor_surfaces() {
    let mut gpu = Gpu::new();
    configure(&mut gpu, json!({"opaque": true}));
    let mut surfaces = Vec::new();
    for index in 0..3 {
        let texture = current(&mut gpu);
        clear(&mut gpu, texture, [1.0, 0.0, f64::from(index) / 2.0, 0.0]);
        gpu.host.pace(CANVAS);
        present(&mut gpu);
        let export = frame(&gpu, |export| !export.pending);
        let frame = export.frame.unwrap_or_else(|| panic!("{export:?}"));
        assert!(export.supported && frame.validate());
        assert_eq!((frame.width, frame.height), (8, 4));
        surfaces.push((frame.surface, frame.key));
    }
    surfaces.dedup();
    assert_eq!(
        surfaces.len(),
        3,
        "a displayed slot must never be rewritten"
    );
    assert_eq!(gpu.host.snapshot(CANVAS), solid([255, 0, 255, 255]));
    gpu.assert_clean();
}

#[test]
fn the_current_texture_starts_transparent_and_expires_after_presentation() {
    let mut gpu = Gpu::new();
    configure(&mut gpu, json!({}));
    let texture = current(&mut gpu);
    assert_eq!(gpu.host.snapshot(CANVAS), solid([0; 4]));
    clear(&mut gpu, texture, [0.0, 0.5, 0.0, 0.5]);
    present(&mut gpu);
    // Premultiplied half green reads back as straight-alpha full green.
    assert_eq!(gpu.host.snapshot(CANVAS), solid([0, 255, 0, 128]));
    gpu.push_scope();
    clear(&mut gpu, texture, [1.0; 4]);
    assert_eq!(gpu.pop_scope()["type"], "validation");
    let next = current(&mut gpu);
    assert_eq!(gpu.host.snapshot(CANVAS), solid([0; 4]));
    clear(&mut gpu, next, [1.0; 4]);
    assert_eq!(gpu.host.snapshot(CANVAS), solid([255; 4]));
    // Reading does not end the frame: the texture stays usable.
    clear(&mut gpu, next, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(gpu.host.snapshot(CANVAS), solid([0, 0, 255, 255]));
    gpu.assert_clean();
}

#[test]
fn srgb_views_float_formats_and_display_p3_convert_for_presentation() {
    let mut gpu = Gpu::new();
    configure(&mut gpu, json!({"viewFormats": ["bgra8unorm-srgb"]}));
    let texture = current(&mut gpu);
    let view = gpu.id();
    gpu.send(
        json!({"op": "createView", "texture": texture, "id": view, "aspect": "all",
        "format": "bgra8unorm-srgb"}),
    );
    clear(&mut gpu, view, [0.215_860_5, 0.0, 0.0, 1.0]);
    present(&mut gpu);
    assert_eq!(gpu.host.snapshot(CANVAS), solid([128, 0, 0, 255]));

    configure(
        &mut gpu,
        json!({"format": "rgba16float", "displayP3": true}),
    );
    let texture = current(&mut gpu);
    // sRGB red expressed in Display P3.
    clear(&mut gpu, texture, [0.917_488, 0.200_287, 0.138_561, 1.0]);
    present(&mut gpu);
    let snapshot = gpu.host.snapshot(CANVAS).unwrap();
    assert!(
        snapshot.pixels[0] >= 254 && snapshot.pixels[1] <= 4 && snapshot.pixels[2] <= 4,
        "{:?}",
        &snapshot.pixels[..4]
    );
    assert!(frame(&gpu, |export| !export.pending).frame.is_some());
    gpu.assert_clean();
}

#[test]
fn destroying_the_current_texture_keeps_the_canvas_usable() {
    let mut gpu = Gpu::new();
    configure(&mut gpu, json!({}));
    let texture = current(&mut gpu);
    gpu.send(json!({"op": "destroy", "id": texture}));
    present(&mut gpu);
    let texture = current(&mut gpu);
    clear(&mut gpu, texture, [1.0; 4]);
    present(&mut gpu);
    assert_eq!(gpu.host.snapshot(CANVAS), solid([255; 4]));
    gpu.send(json!({"op": "destroyDevice", "device": DEVICE}));
    gpu.wait("lost", |event| event["event"] == "lost");
    current(&mut gpu);
    present(&mut gpu);
    assert_eq!(gpu.host.snapshot(CANVAS), None);
    assert_eq!(gpu.host.frame(CANVAS).frame, None);
}

/// A frame that never reports its completion makes every later one wait for the whole pacing
/// timeout. Hardware drivers did that after a resize, which this software adapter does not show.
#[test]
fn resizing_with_frames_in_flight_keeps_the_next_frames_flowing() {
    let mut gpu = Gpu::new();
    let mut paced = Duration::ZERO;
    for index in 0..60 {
        configure(
            &mut gpu,
            json!({"height": 256 + 256 * (index / 2 % 2), "width": 1024}),
        );
        let texture = current(&mut gpu);
        clear(&mut gpu, texture, [1.0; 4]);
        present(&mut gpu);
        let started = Instant::now();
        gpu.host.pace(CANVAS);
        paced = paced.max(started.elapsed());
        if index % 7 == 6 {
            gpu.send(json!({"op": "unconfigureCanvas", "canvas": CANVAS}));
        }
    }
    // A canvas that fell back to CPU snapshots never has one again.
    frame(&gpu, |export| !export.pending && export.frame.is_some());
    assert!(paced < Duration::from_millis(200), "{paced:?}");
    gpu.assert_clean();
}
