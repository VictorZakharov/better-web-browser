use super::*;

const SHADER: &str = "
struct Out { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var nearest: sampler;
@vertex fn vertex(@location(0) position: vec2f, @location(1) uv: vec2f) -> Out {
    return Out(vec4f(position, 0.5, 1.0), uv);
}
@fragment fn fragment(in: Out) -> @location(0) vec4f {
    return textureSample(image, nearest, in.uv);
}";

const PIXELS: [u8; 16] = [
    255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
];

struct Scene {
    pipeline: u64,
    group: u64,
    vertices: u64,
    indices: u64,
}

/// A 2x2 image over an indexed quad that covers the whole target.
fn scene(gpu: &mut Gpu) -> Scene {
    let image = gpu.texture([2, 2, 1], "rgba8unorm", 4 | 2);
    gpu.send_with(
        json!({"op": "writeTexture", "device": DEVICE, "size": [2, 2, 1],
            "destination": {"texture": image, "aspect": "all"}, "layout": {"bytesPerRow": 8}}),
        PIXELS.to_vec(),
    );
    let sampler = gpu.create(
        "createSampler",
        json!({"addressModeU": "clamp-to-edge", "addressModeV": "clamp-to-edge",
            "addressModeW": "clamp-to-edge", "magFilter": "nearest", "minFilter": "nearest",
            "mipmapFilter": "nearest", "lodMinClamp": 0, "lodMaxClamp": 32, "maxAnisotropy": 1}),
    );
    let vertices = gpu.buffer(64, 0x20 | 8);
    let corners: [f32; 16] = [
        -1., 1., 0., 0., 1., 1., 1., 0., -1., -1., 0., 1., 1., -1., 1., 1.,
    ];
    gpu.send_with(
        json!({"op": "writeBuffer", "device": DEVICE, "buffer": vertices, "offset": 0}),
        corners
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect(),
    );
    let indices = gpu.buffer(12, 0x10 | 8);
    gpu.send_with(
        json!({"op": "writeBuffer", "device": DEVICE, "buffer": indices, "offset": 0}),
        [0_u16, 1, 2, 2, 1, 3]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect(),
    );
    let module = gpu.create("createShaderModule", json!({"code": SHADER}));
    let stencil = json!({"compare": "always", "failOp": "keep", "depthFailOp": "keep",
        "passOp": "keep"});
    let pipeline = gpu.create(
        "createRenderPipeline",
        json!({
            "vertex": {"stage": {"module": module}, "buffers": [{"arrayStride": 16,
                "stepMode": "vertex", "attributes": [
                    {"shaderLocation": 0, "offset": 0, "format": "float32x2"},
                    {"shaderLocation": 1, "offset": 8, "format": "float32x2"}]}]},
            "primitive": {"topology": "triangle-list", "frontFace": "ccw", "cullMode": "none"},
            "depthStencil": {"format": "depth24plus", "depthWriteEnabled": true,
                "depthCompare": "less", "stencilFront": stencil, "stencilBack": stencil,
                "stencilReadMask": u32::MAX, "stencilWriteMask": u32::MAX, "depthBias": 0,
                "depthBiasSlopeScale": 0, "depthBiasClamp": 0},
            "multisample": {"count": 1, "mask": u32::MAX},
            "fragment": {"stage": {"module": module},
                "targets": [{"format": "rgba8unorm", "writeMask": 15}]},
        }),
    );
    let layout = gpu.id();
    gpu.send(json!({"op": "pipelineLayoutOf", "pipeline": pipeline, "id": layout, "index": 0}));
    let group = gpu.create(
        "createBindGroup",
        json!({"layout": layout, "entries": [
            {"binding": 0, "resource": image}, {"binding": 1, "resource": sampler}]}),
    );
    Scene {
        pipeline,
        group,
        vertices,
        indices,
    }
}

fn draw(packet: &mut Packet, scene: &Scene) {
    packet
        .op("setPipeline", &[scene.pipeline as f64])
        .op("setBindGroup", &[0.0, scene.group as f64, 0.0])
        .op(
            "setVertexBuffer",
            &[0.0, scene.vertices as f64, 0.0, f64::NAN],
        )
        .op(
            "setIndexBuffer",
            &[scene.indices as f64, 16.0, 0.0, f64::NAN],
        )
        .op("drawIndexed", &[6.0, 1.0, 0.0, 0.0, 0.0]);
}

fn pass(target: u64, depth: u64) -> Value {
    json!({
        "colorAttachments": [{"view": target, "loadOp": "clear", "storeOp": "store",
            "clearValue": [0.0, 0.0, 0.0, 1.0]}],
        "depthStencilAttachment": {"view": depth, "depthLoadOp": "clear",
            "depthStoreOp": "store", "depthClearValue": 1.0},
    })
}

fn expected() -> Vec<u8> {
    let rows = [&PIXELS[..8], &PIXELS[8..]];
    rows.into_iter()
        .flat_map(|row| [row, row])
        .flat_map(|row| [&row[..4], &row[..4], &row[4..], &row[4..]].concat())
        .collect()
}

#[test]
fn an_indexed_textured_quad_with_depth_has_exact_pixels() {
    let mut gpu = Gpu::new();
    let scene = scene(&mut gpu);
    let target = gpu.texture([4, 4, 1], "rgba8unorm", 16 | 1);
    let depth = gpu.texture([4, 4, 1], "depth24plus", 16);
    let mut packet = Packet::default();
    packet.begin("beginRenderPass", pass(target, depth), 1);
    draw(&mut packet, &scene);
    packet.op("end", &[]);
    gpu.submit(&packet);
    assert_eq!(gpu.read_texture(target, 4, 4), expected());
    gpu.assert_clean();
}

#[test]
fn a_render_bundle_draws_the_same_pixels() {
    let mut gpu = Gpu::new();
    let scene = scene(&mut gpu);
    let target = gpu.texture([4, 4, 1], "rgba8unorm", 16 | 1);
    let depth = gpu.texture([4, 4, 1], "depth24plus", 16);
    let mut recorded = Packet::default();
    draw(&mut recorded, &scene);
    let bundle = gpu.id();
    gpu.send_with(
        json!({"op": "encodeBundle", "device": DEVICE, "id": bundle, "layout": {
            "colorFormats": ["rgba8unorm"], "depthStencilFormat": "depth24plus",
            "sampleCount": 1}}),
        recorded.bytes(),
    );
    let mut packet = Packet::default();
    packet
        .begin("beginRenderPass", pass(target, depth), 1)
        .op("executeBundles", &[1.0, bundle as f64])
        .op("end", &[]);
    gpu.submit(&packet);
    assert_eq!(gpu.read_texture(target, 4, 4), expected());
    gpu.assert_clean();
}

#[test]
fn external_images_convert_and_flip() {
    let mut gpu = Gpu::new();
    let target = gpu.texture([2, 2, 1], "bgra8unorm", 16 | 2 | 1);
    gpu.send_with(
        json!({"op": "copyExternalImage", "device": DEVICE, "sourceWidth": 2, "sourceHeight": 2,
            "flipY": true, "destination": {"texture": target, "aspect": "all"},
            "size": [2, 2, 1]}),
        PIXELS.to_vec(),
    );
    assert_eq!(
        gpu.read_texture(target, 2, 2),
        [
            255, 0, 0, 255, 255, 255, 255, 255, 0, 0, 255, 255, 0, 255, 0, 255
        ]
    );
    gpu.assert_clean();
}
