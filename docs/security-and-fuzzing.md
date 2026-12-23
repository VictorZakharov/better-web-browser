# Hostile-input limits and fuzzing

Breeze treats all network and document bytes as hostile. The limits below are implementation
security boundaries, not web-platform compatibility targets. They live in `src/limits.rs` so a
review can audit the complete policy without hunting through parsers and platform adapters.

## Enforced budgets

| Boundary | Current limit | Behavior at the boundary |
|---|---:|---|
| HTML source | 8 MiB | Truncate at a UTF-8 boundary and retain an actionable document diagnostic. |
| DOM | 100,000 nodes; depth 512 | Stop streaming parser input, prune excess post-parse nodes iteratively, and reject script mutations that would exceed the budget. |
| HTML parse diagnostics | 256 | Retain the first errors and discard further diagnostics. |
| Benchmark selector diagnostics | 32 selectors, 4 KiB each, 2 MiB output | Evaluate only in the renderer and reject or replace over-budget output. |
| Rendered text | 2 MiB | Truncate Reader/document text before extending its backing string. |
| CSS | 4 MiB/source; 20,000 rules; nesting 64; 256 declarations/rule | Truncate source and stop bounded parser loops while retaining valid rules already parsed. |
| URLs | 16 KiB | Reject navigation addresses and URL resolution before parsing; embedded image data URLs have a separate 8 MiB boundary. |
| Fetch | 16 MiB/buffered response; 64 MiB/script stream; 64 KiB/preflight; 20 redirects | Abort streaming transport reads and reject excessive redirects. |
| Script stream credit | 256 KiB/active response; 4 MiB/renderer in-flight delivery | Park unconsumed responses; consumption resumes them. EOF, abort, navigation, and renderer exit release credit. Application-retained bodies and clone branches remain subject to the response limit, not this queue limit. |
| Page resources | 32 MiB aggregate | Stop admitting additional fetched resource bodies for the document. |
| JavaScript | 16 MiB per source; 32 MiB per page realm; 32 dynamic scripts; 10 s per author V8 entry | Reject excess code, stop dynamic-script admission, and terminate runaway V8 execution. Tests use the production execution deadline. The private regular-expression isolate retains a 2 s bound. |
| Script tasks | 10,000 DOM tree/stylesheet mutations; 128 timer callbacks/slice | Reject further host calls that could grow or structurally rebuild a document, or yield the timer slice so one task cannot grow without bound. Attribute and character-data updates do not grow the tree; they remain bounded by the 10 s V8-entry deadline and 1 GiB renderer Job. Unit tests use a lower tree-mutation threshold for fast boundary regressions. A measured YouTube hydration batch reached 25,000 total writes but contained only 226 child-list changes, demonstrating why total attribute writes are not a useful document-growth boundary. |
| Raster images | 16 MiB encoded; 32,768 px/axis; 32 Mi pixels; 128 MiB decoded; 197 decoded identities/document | Configure the `image` decoder's pre-allocation limits, verify the exact pixel product before copying pixels, and bound the aggregate HTML/CSS/SVG/media image map shared with presentation IPC. |
| SVG | 4 MiB source; 32 Mi pixels | Reject source before the third-party parser and reject dimensions before allocating the render pixmap. |
| Fonts | 32 MiB input/output; 256 WOFF tables | Validate container offsets, table counts, compressed sizes, and declared output size before allocation/decompression. |
| IPC | 256 KiB control frames; 8 MiB image frames; 16 KiB diagnostics | Reject frame headers before allocating payload buffers and truncate diagnostics at UTF-8 boundaries. |
| Native document input | 64 KiB text values; monotonic per-document event sequence | Drop stale documents or sequences before DOM dispatch; retain the latest unsent continuous state within each run, with clicks, keys, focus, and lifecycle inputs as ordering barriers. |
| Renderer process | one child; 1 GiB process/job memory | A Windows Job Object prevents child creation and terminates the renderer when containment is lost or a budget is exceeded. |
| Renderer liveness | 3 s without heartbeat plus 12 s kill grace after first paint | Keep pipe writes off the broker watchdog, terminate the renderer Job automatically, preserve the browser process, and attempt one bounded reload of a previously presented document. First presentation has a separate 25 s ceiling. |

Network response limits apply to bytes delivered by the WinHTTP transport after its protocol
processing. Image, SVG, and font consumers enforce their own tighter decoded-form budgets as a
second boundary. Remote-document decoding, parsing, JavaScript/DOM, style/layout, Workers, and
resource decoding run in the capability-free per-tab renderer. The browser validates bounded Fetch
intents and immutable presentation output, retains network/cookie and OS authority, and contains a
fatal renderer exit to that tab. Native pointer, keyboard, text, focus, scroll, viewport, and
visibility changes cross typed IPC with `DocumentId` and event sequence checks. Native controls
round-trip only renderer-issued `NodeId` values, and accepted presentation revisions receive an
explicit browser acknowledgement after native-control projection and final presentation.

## Interpreting JavaScript execution failures

The V8 execution deadline aborts the current invocation; it does not automatically destroy the
retained document realm. Later timer tasks can still run. Changes made to JavaScript state and the
DOM before interruption remain, and an interrupted one-shot timer is not retried. Consequently, a
site can remain partially updated even while its other scripts, network requests, or audio continue.

The benchmark field `javascript_runtime_stopped` reports realm cancellation or an evaluator failure
that stopped the runtime, not whether every task succeeded. A value of `false` alongside an
execution-time-limit entry in `javascript_errors` is a failed invocation, not a clean run. Review
those errors and the visible result together. The retained-runtime timeout regression covers partial
mutations, an uncatchable interruption, and successful execution of a later independent timer.
The production author-task deadline is ten seconds per V8 entry for a document. A worker has ten
minutes, because long computation is what workers are for and one never blocks its page; closing or
terminating it still interrupts it at once. The implementation lives in
`src/engine/script/engine/watchdog.rs`. Explicit agent cancellation is different: it permanently
retires the agent and interrupts active JavaScript from another thread. Worker termination does
not depend on admission to its bounded command mailbox. See [script execution policy](script-execution-policy.md)
for ownership, recovery, and the independent renderer-process containment boundary.

Native ANGLE compilation uses a renderer-wide four-worker delegate pool with a
128-entry bounded mailbox. It does not create one unbounded compiler pool per
context or load external browser libraries. ANGLE retains native task lifetimes;
the single GPU owner quiesces workers before the pinned provider resets its
process-wide platform methods during display initialization. JavaScript
interruption is not cancellation of a native compiler call: independent renderer
Job termination remains its hard backstop. See
[compiler scheduling](webgl-compiler-scheduling.md) for the exact ABI and bounds.

## Fuzz targets

Six deterministic entry points exercise the highest-risk owned boundaries:

- full-document HTML tokenization/tree construction;
- fragment parsing and replacement;
- CSS stylesheet parsing and cascade construction;
- URL normalization and relative resolution;
- direct DOM mutation sequences; and
- JavaScript DOM-host bindings.

The target implementations are shared between libFuzzer and `tests/hostile_input.rs`. Stable Windows
CI replays every committed seed on each source pull request; the scheduled/manual Linux workflow
runs true coverage-guided libFuzzer campaigns with Rust nightly 2026-08-15, `cargo-fuzz` 0.13.2, and
`libfuzzer-sys` 0.4.13. Each input has a five-second timeout and each target has a 1 GiB RSS limit;
either boundary is a failing finding. See `fuzz/README.md` for exact commands.

Checked-in seeds are authored for this repository. A discovered crash or hang is not considered
fixed until its minimized input is committed to the corresponding corpus and succeeds under stable
regression replay. Fuzz artifacts, coverage output, and build output stay ignored.

## Review checklist

When adding an input boundary or decoder:

1. Add a named limit to `src/limits.rs` and document rejection or truncation behavior here.
2. Reject impossible sizes and counts before expensive parsing, allocation, or decompression.
3. Prefer one bounded parse; do not parse untrusted bytes twice merely to obtain metadata.
4. Add a deterministic hostile-input regression and extend a fuzz target when applicable.
5. Keep user-visible failures actionable and fail the resource or renderer without crashing the UI.
