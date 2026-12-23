//! WGSL that needs rewriting before Direct3D's system compiler accepts it.
use super::compute::{bind, dispatch, pipeline, words};
use super::*;

fn run(code: &str, size: u64, read: u64) -> Vec<u32> {
    let mut gpu = Gpu::new();
    let storage = gpu.buffer(size, 0x80 | 4);
    let staging = gpu.buffer(read, 1 | 8);
    let pipeline = pipeline(&mut gpu, code);
    let group = bind(&mut gpu, pipeline, storage);
    let mut packet = dispatch(pipeline, group, 1);
    packet.op(
        "copyBufferToBuffer",
        &[storage as f64, 0.0, staging as f64, 0.0, read as f64],
    );
    gpu.submit(&packet);
    let result = words(&gpu.read(staging, read));
    gpu.assert_clean();
    result
}

#[test]
fn dynamically_indexed_vector_components_can_be_stored() {
    let code = "
        struct Output { @builtin(position) place: vec4f, @location(0) weights: vec3f }
        struct Nested { rows: array<vec4u, 3>, flag: vec2<bool> }
        @group(0) @binding(0) var<storage, read_write> data: array<u32>;
        var<private> shared_state: vec4u;
        fn put(target_vector: ptr<function, vec3u>, lane: u32) { (*target_vector)[lane] = 7u; }
        @compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3u) {
            let lane = id.x + 1u;
            var output: Output;
            output.weights = vec3f(0);
            output.weights[lane] = 2.0;
            var matrix = mat3x3f();
            matrix[lane][i32(lane)] = 3.0;
            matrix[lane + 1u] = vec3f(0, 0, 5);
            var nested: Nested;
            for (var row = lane; row < 3u; row++) {
                nested.rows[row][row] += row;
                nested.flag[row - 1u] = true;
            }
            shared_state[lane + 1u] = 4u;
            var argument = vec3u(1);
            put(&argument, lane);
            // Out of range: any component may change, memory stays intact.
            var outside = vec2u(5, 5);
            outside[lane + 9u] = 5u;
            data[0] = u32(dot(output.weights, vec3f(1, 10, 100)));
            data[1] = u32(matrix[1][1] + matrix[0][1] + matrix[1][0] + 10 * matrix[2][2] + matrix[2][1]);
            data[2] = nested.rows[1][1] * 10u + nested.rows[2][2] + nested.rows[2][1];
            data[3] = shared_state.x + shared_state.z * 10u;
            data[4] = argument.x + argument.y * 10u + argument.z * 100u;
            data[5] = outside.x + outside.y + u32(all(nested.flag));
        }";
    assert_eq!(run(code, 24, 24), [20, 53, 12, 40, 171, 11]);
}

#[test]
fn storage_structs_may_hold_very_large_arrays() {
    let code = "
        struct Lists { count: atomic<u32>, items: array<u32, 100000> }
        @group(0) @binding(0) var<storage, read_write> lists: Lists;
        @compute @workgroup_size(1) fn main() {
            lists.items[1] = arrayLength() + atomicAdd(&lists.count, 3u);
            lists.items[2] = lists.items[99999];
        }"
    .replace("arrayLength()", "9u");
    assert_eq!(run(&code, 400_004, 12), [3, 0, 9]);

    // The buffer must still cover the declared length.
    let mut gpu = Gpu::new();
    let small = gpu.buffer(1024, 0x80);
    let pipeline = pipeline(&mut gpu, &code);
    gpu.push_scope();
    let group = bind(&mut gpu, pipeline, small);
    let packet = dispatch(pipeline, group, 1);
    gpu.submit(&packet);
    assert_eq!(gpu.pop_scope()["type"], "validation");
}

#[test]
fn an_invalid_shader_keeps_its_own_diagnostics() {
    let mut gpu = Gpu::new();
    gpu.push_scope();
    gpu.create(
        "createShaderModule",
        json!({"code": "fn f(i: u32) { var v = vec3f(); v[i] = 1.0; let x: u32 = 1.5; }"}),
    );
    assert_eq!(gpu.pop_scope()["type"], "validation");
    let (log, _) = gpu.wait("compiler message", |event| event["event"] == "log");
    let message = log["message"].as_str().unwrap();
    assert!(message.contains("wgsl:1:"), "{message}");
}
