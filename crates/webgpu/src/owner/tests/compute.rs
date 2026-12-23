use super::*;

const DOUBLE: &str = "@group(0) @binding(0) var<storage, read_write> data: array<u32>;
@compute @workgroup_size(4) fn main(@builtin(global_invocation_id) id: vec3u) {
    data[id.x] = data[id.x] * 2u + 1u;
}";

pub(super) fn pipeline(gpu: &mut Gpu, code: &str) -> u64 {
    let module = gpu.create("createShaderModule", json!({"code": code}));
    gpu.create(
        "createComputePipeline",
        json!({"compute": {"module": module}}),
    )
}

pub(super) fn bind(gpu: &mut Gpu, pipeline: u64, buffer: u64) -> u64 {
    let layout = gpu.id();
    gpu.send(json!({"op": "pipelineLayoutOf", "pipeline": pipeline, "id": layout, "index": 0}));
    gpu.create(
        "createBindGroup",
        json!({"layout": layout, "entries": [{"binding": 0, "resource": buffer}]}),
    )
}

pub(super) fn dispatch(pipeline: u64, group: u64, count: u32) -> Packet {
    let mut packet = Packet::default();
    packet
        .begin("beginComputePass", json!({}), 1)
        .op("setPipeline", &[pipeline as f64])
        .op("setBindGroup", &[0.0, group as f64, 0.0])
        .op("dispatchWorkgroups", &[f64::from(count), 1.0, 1.0])
        .op("end", &[])
        .op("usePass", &[0.0]);
    packet
}

pub(super) fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect()
}

#[test]
fn compute_writes_exact_values_through_write_copy_and_map() {
    let mut gpu = Gpu::new();
    let storage = gpu.buffer(32, 0x80 | 4 | 8);
    let staging = gpu.buffer(32, 1 | 8);
    let input: Vec<u8> = (0..8_u32).flat_map(u32::to_le_bytes).collect();
    gpu.send_with(
        json!({"op": "writeBuffer", "device": DEVICE, "buffer": storage, "offset": 0}),
        input,
    );
    let pipeline = pipeline(&mut gpu, DOUBLE);
    let group = bind(&mut gpu, pipeline, storage);
    let mut packet = dispatch(pipeline, group, 2);
    packet.op(
        "copyBufferToBuffer",
        &[storage as f64, 0.0, staging as f64, 0.0, f64::NAN],
    );
    gpu.submit(&packet);
    assert_eq!(words(&gpu.read(staging, 32)), [1, 3, 5, 7, 9, 11, 13, 15]);
    gpu.assert_clean();
}

#[test]
fn written_mappings_reach_the_gpu() {
    let mut gpu = Gpu::new();
    let source = gpu.create(
        "createBuffer",
        json!({"size": 16, "usage": 2 | 4, "mapped": true}),
    );
    gpu.send_with(
        json!({"op": "writeMapped", "buffer": source, "ranges": [[0, 4], [8, 8]]}),
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
    );
    gpu.send(json!({"op": "unmapBuffer", "buffer": source}));
    let staging = gpu.buffer(16, 1 | 8);
    let mut packet = Packet::default();
    packet.op(
        "copyBufferToBuffer",
        &[source as f64, 0.0, staging as f64, 0.0, 16.0],
    );
    gpu.submit(&packet);
    assert_eq!(
        gpu.read(staging, 16),
        [1, 2, 3, 4, 0, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12]
    );
    gpu.assert_clean();
}

#[test]
fn hostile_shaders_stay_inside_their_buffer_and_terminate() {
    let mut gpu = Gpu::new();
    let storage = gpu.buffer(16, 0x80 | 4 | 8);
    let staging = gpu.buffer(16, 1 | 8);
    // Out-of-bounds stores must not fault or reach other memory.
    let pipeline = pipeline(
        &mut gpu,
        "@group(0) @binding(0) var<storage, read_write> data: array<u32>;
        @compute @workgroup_size(1) fn main() {
            for (var i = 0u; i < 64u; i++) { data[i * 4096u + 1u] = 7u; }
        }",
    );
    let group = bind(&mut gpu, pipeline, storage);
    let mut packet = dispatch(pipeline, group, 1);
    packet.op(
        "copyBufferToBuffer",
        &[storage as f64, 0.0, staging as f64, 0.0, 16.0],
    );
    gpu.submit(&packet);
    let result = words(&gpu.read(staging, 16));
    assert_eq!((result[0], result[1]), (0, 7));
    gpu.assert_clean();
}

#[test]
fn async_pipelines_resolve_or_reject_without_uncaptured_errors() {
    let mut gpu = Gpu::new();
    let module = gpu.create("createShaderModule", json!({"code": DOUBLE}));
    let id = gpu.id();
    gpu.call(
        json!({"op": "createComputePipeline", "device": DEVICE, "id": id,
        "compute": {"module": module}}),
    );
    let (event, _) = gpu.settle(json!({"op": "createComputePipeline", "device": DEVICE,
        "id": id + 1000, "compute": {"module": module, "entryPoint": "missing"}}));
    assert_eq!(event["event"], "reject");
    assert_eq!(event["name"], "GPUPipelineError:validation");
    gpu.assert_clean();
}

#[test]
fn completion_promises_follow_submission_order() {
    let mut gpu = Gpu::new();
    let storage = gpu.buffer(16, 0x80 | 8);
    let pipeline = pipeline(&mut gpu, DOUBLE);
    let group = bind(&mut gpu, pipeline, storage);
    let packet = dispatch(pipeline, group, 1);
    for request in 1..=4_u64 {
        gpu.submit(&packet);
        gpu.send(json!({"op": "workDone", "device": DEVICE, "request": request}));
    }
    gpu.wait("last completion", |event| event["request"] == 4);
    let order: Vec<_> = gpu
        .seen
        .iter()
        .filter_map(|(event, _)| event["request"].as_u64())
        .collect();
    assert_eq!(order, [1, 2, 3]);
}
