# Pinned wgpu fork

Breeze uses MIT OR Apache-2.0 [wgpu 31.0.1](https://github.com/gfx-rs/wgpu/tree/v31.0.1) at [fork commit `6f62967c3466074d678c74fccfd96d40109e9b36`](https://github.com/VictorZakharov/wgpu/commit/6f62967c3466074d678c74fccfd96d40109e9b36). The fork starts at upstream tag `v31.0.1` (`c1581b33f57e9fa48a2fa9dcaa2f7d367abd4951`). Its branch `breeze-31.0.1` carries the changes; [the comparison](https://github.com/gfx-rs/wgpu/compare/v31.0.1...VictorZakharov:wgpu:breeze-31.0.1) shows every change. The changes make programs that follow the WebGPU and WGSL specifications work, and reject programs that break rules the conformance suite checks.

Naga, the shader compiler:

- Constant evaluation of `mix`, `smoothstep`, `quantizeToF16`, `ldexp`, `modf`, `frexp`, `transpose`, `determinant`, `bitcast`, every pack and unpack function, and shifts of untyped integers. Untyped arguments to `modf`, `frexp`, `ldexp`, `distance`, `faceForward`, `reflect` and `refract`.
- `&&` and `||` leave out a right-hand side that cannot matter, in constants and in overrides. Errors in overridable expressions count only when the value is used.
- Rejection of non-finite results, of bad `clamp`, `smoothstep` and `ldexp` arguments that are known early, of loops without an exit, of function attributes elsewhere, of null characters, of depth textures in `textureSampleGrad`, and of atomics outside read-write storage and workgroup memory.
- `@diagnostic` attributes on statements, bodies and functions. `@align` raises the alignment of its struct. Untyped integers work as derivative arguments. The bias of `textureSampleBias` is clamped the same way on every driver.
- `requires texture_formats_tier1;`. Modules may name 16-bit normalized storage formats; creating the layout checks the device feature.
- `snorm10-10-10-2` vertex attributes. DXGI has no such format, so the shader converts them.

wgpu-core and wgpu-hal:

- A bind group or view of a destroyed resource is valid. Submitting commands that use it is the error.
- A draw or dispatch fails when one shader stage could write the same memory through two bindings.
- Depth and integer textures need a non-filtering sampler. Layouts derived from a shader use one.
- Render passes and bundles compare `depthReadOnly` and `stencilReadOnly` as written, even for an aspect the format lacks.
- A pipeline may use four samples with every renderable format. Creating the attachment still requires support.
- Direct3D 12 orders writes to write-only storage textures.

`naga/tests/naga/const_builtins.rs` and `hlsl_vertex_formats.rs` in the fork, and `src/engine/script/tests/webgpu/rules.rs` here, cover these changes.

`Cargo.toml` and `fuzz/Cargo.toml` override all eight packages of the wgpu family, because crates.io's copies and the fork's would otherwise be linked side by side. Remove an override when an upstream release contains the same behavior and passes those tests.
