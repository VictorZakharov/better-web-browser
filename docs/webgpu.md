# WebGPU

Breeze implements [WebGPU](https://gpuweb.github.io/gpuweb/) for secure pages and dedicated workers on Windows. `crates/webgpu` owns devices through `wgpu-core` and its Direct3D 12 backend; `src/engine/script/bootstrap/webgpu/` holds the JavaScript interfaces. Pages that never call `requestAdapter()` create no thread, device or GPU memory.

## Ownership

Each realm (one document or one worker) has at most one owner thread. That thread holds every adapter, device and resource of the realm and is the only code that calls `wgpu-core`. The realm talks to it through one ordered queue of messages.

JavaScript allocates every object identity, so `createBuffer()` and the other synchronous calls post a message and return without waiting. The owner validates in queue order, which is exactly the order the specification's device timeline requires. Only promises, explicit pixel reads (`drawImage`, `toBlob`, `transferToImageBitmap`) and frame pacing wait for the owner.

| Direction | Contents |
| --- | --- |
| Page to owner | One JSON message per operation (`crates/webgpu/src/protocol.rs`), with an optional owned byte buffer for uploads |
| Page to owner | One packet of little-endian doubles per command encoder or render bundle (`crates/webgpu/src/commands/`); operation numbers come from `operations.json`, which the bootstrap includes |
| Owner to page | Ordered events: promise results, uncaptured errors and device loss. A WebGPU task source polls them: every 1–4 ms while a promise is pending, every second when idle |

Dropping a JavaScript wrapper releases its native object through a `FinalizationRegistry`. Encoders keep the wrappers they name until `finish()`, because the owner sees those objects only when the packet arrives. A native object keeps everything it references alive. Wrappers are small and native objects are not, so the bindings report native memory to V8; dropped devices and textures are then collected before they exhaust the renderer. A device alone costs 35–45 MiB with current drivers.

Navigation, worker termination and `device.destroy()` stop the owner thread or device. At most 24 realms per renderer process can own a thread.

## Limits and accounting

The adapter reports one of two limit sets: the specification's defaults, or a common desktop set when the hardware allows it. Exact hardware limits are not exposed, because they identify devices. `timestamp-query` is not exposed for the same reason and because it is a high-resolution clock.

Buffers and textures are charged to a process-wide ledger before allocation. A refused allocation is an `out-of-memory` error, not a crash. A page that posts more than 64 MiB of uploads ahead of the owner waits for it to catch up.

## Mapping

Mapped memory is ordinary JavaScript memory. A read mapping arrives with the promise's result; written ranges are copied back at `unmap()`. The contents of `MAP_WRITE` buffers are remembered in JavaScript, because only mappings can change them and reading write-combined memory is slow. `unmap()`, `destroy()` and `device.destroy()` detach every mapped `ArrayBuffer`.

## Canvas presentation

A configured canvas has one drawing texture per frame. At the page's next paint checkpoint, or about one display refresh later for canvases that are never painted, the frame ends: the texture expires and the owner copies it to one of three shared Direct3D 11 surfaces. The browser composes those surfaces like WebGL frames; see [GPU Canvas presentation](gpu-canvas-presentation.md). When GPU composition is unavailable the renderer reads the same frame back as pixels.

A page can run at most two presentations ahead of the GPU. `getCurrentTexture()` then waits, for up to 250 ms, so a slow GPU cannot queue unlimited frames.

`rgba16float` canvases and `display-p3` are converted to 8-bit sRGB for presentation. `toneMapping: {mode: 'extended'}` is accepted and displayed as `standard`.

## Security

- The interfaces exist only in secure contexts. Frames follow the same rule as other secure-context features here, so embedded documents have no `navigator.gpu` yet.
- Images, canvases and videos must be origin-clean before their pixels can enter a texture.
- Shaders are translated by Naga with bounds checks on every buffer and array access, and loops cannot be assumed to terminate. Workgroup memory is zero-initialized.
- Direct3D runs inside the renderer's AppContainer and memory limit.

## Shader compilation

Naga translates WGSL to HLSL, and Microsoft's DirectX Shader Compiler (DXC) turns that into bytecode. `scripts/prepare-dxc.ps1` places a pinned, checksummed official `dxcompiler.dll` beside the executable. Without that file Breeze uses FXC, the older compiler that is part of Windows, which takes several times longer on large shaders. The browser process gives its AppContainer profile read access to that one file, because the renderer cannot otherwise read an ordinary folder. Compilation messages appear in the page's console as well as in `getCompilationInfo()`. Paths of the local machine are removed from compiler errors before a page can read them.

FXC refuses some valid HLSL, and the fallback has to accept every page. `crates/webgpu/src/owner/fxc.rs` rewrites those shapes in Naga's intermediate form before translation, and leaves every other shader untouched:

| WGSL | FXC's objection | Rewrite |
| --- | --- | --- |
| `v[i] = x` on a local vector or matrix column | `X3500`, not natively addressable | One `select()` per component |
| `s.a[i] = x` on an array inside a local structure | `X3500` inside a loop | Copy the array out, store, copy it back |
| A storage buffer declared with an array of more than 65,536 elements | `X3059`, array dimension | A runtime-sized array, which has the same layout |

`create*PipelineAsync()` compiles on two background threads. The synchronous calls compile on the owner thread, so they delay GPU work but never the page.

## Omissions

Not exposed, so feature checks see them as unsupported: `timestamp-query`, `shader-f16`, `subgroups`, `texture-formats-tier1`, `texture-formats-tier2`. `shader-f16` and `subgroups` need DXC, and what a page can use should not depend on an optional file; the others need more work on formats and queries.

Differences that come from wgpu, Naga or FXC and are not worked around:

- wgpu-hal compiles without FXC's `D3DCOMPILE_IEEE_STRICTNESS`, so the optimizer may assume that no value is NaN. For example, it removes `max(0, …)` around `pow()`, and a negative base then stays NaN instead of becoming 0.
- Naga cannot evaluate some built-in functions in constant expressions, such as `const c = pack4x8unorm(v);`. The same call works in a function body outside a `const`.
- Two passes that write the same texels of a write-only storage texture, with no other use between them, are not ordered. wgpu-hal 31 inserts that barrier only for read-write storage textures.
- Binding a destroyed resource is an error when the bind group is created. The specification reports it at `submit()`.
- The `snorm10-10-10-2` vertex format is a `TypeError`.

A canvas transferred to a worker renders, but the page does not show the worker's frames. The same is true of 2D and WebGL canvases in workers.

`importExternalTexture()` copies the video frame instead of sharing the decoder's surface.

## Tests

- `cargo test -p breeze-webgpu` runs the owner on Direct3D's software adapter and compares exact results.
- `cargo test --lib tests::webgpu::` runs the JavaScript interfaces on the same adapter, in a page and in a worker.
- `cargo test --test renderer_process webgpu` computes and draws inside the contained renderer process.

web-platform-tests has no WebGPU suite; the [conformance suite](https://github.com/gpuweb/cts) is published separately. It runs unmodified in Breeze from a page that imports its published modules, so it is not copied into this repository.
