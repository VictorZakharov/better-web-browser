# Renderer memory pressure and engine boundaries

The renderer remains inside a broker-enforced Windows Job limit: 1 GiB by
default, or 6 GiB when the user selects the opt-in 3D budget in Options and
restarts the browser. The selection is persisted in the browser profile and
passed to the Job and child from the same typed launch policy; page code cannot
change it. Each renderer has its own limit, not a shared browser-wide allowance.
The graphics profile previously allowed 2 GiB. High-quality fullscreen captures
reached 2,092,449,792 bytes of private commit and still refused render-target
storage after driver cleanup, so it became 3 GiB. WebGPU moved native devices and
their video memory into the same process: a game with 50 workers, 6,900 GPU
buffers and 430 MiB of textures held 3.8 GiB in its first town, 1.4 GiB of it on
the GPU. The limit is therefore 6 GiB. WebGL's storage ledger, which
counts two copies, is 2560 MiB, and WebGPU's is 2 GiB. The default stays 1 GiB with 512 MiB
for either API.

Two measures keep long-lived worker pools small. The allocator commits a page
only as far as it is used, because every thread keeps pages for each size class.
A worker without a task or a due timer for one second tells V8 once that memory
is needed, which collects its garbage and drops finished compile jobs that would
otherwise wait for the next script entry.

V8's individual heap limits cannot describe that process-wide budget: dedicated
workers, native image/Canvas resources, ANGLE, shader compilation and IPC storage
all consume the same process. This policy is an embedder signal to V8, not a
claim that one subsystem's ledger measures the entire process.

## Pressure coordination

The Windows process sampler reads private commit and working-set fields without
modifying handle ownership. An unavailable sample is not treated as zero memory
or evidence of recovery. A shared monotonic policy samples at most once every
250 ms and emits advice epochs consumed once by each V8 agent.

Moderate advice begins at 5/8 of the selected process limit; critical advice
begins at 13/16. Recovery uses hysteresis (below 3/4 to leave critical, below
1/2 to leave moderate). At the default 1 GiB these are 640/832 MiB and
768/512 MiB respectively. Stable high pressure does not repeatedly force
collections. A further 1/16 of the limit (64 MiB by default) growth may request
another pulse only after a five-second cooldown. Arithmetic
is checked or saturating; unavailable observations preserve the previous state.

Each agent delivers advice at a completed HTML task boundary after its Promise
checkpoint. The normal cancellation/entered-isolate guard surrounds V8's native
notification. No author callback, extra task pumping, kept-WeakRef clearing, or
increased script deadline is involved. Cancelled delivery does not acknowledge
an epoch. V8 decides which unreachable storage to reclaim; live ArrayBuffers
and author-visible objects must remain intact.

Opt-in diagnostics report notification counts, elapsed/max time and observed
process-private high-water separately from author execution and GC callback
spans. Worker pressure rows obey the existing bounded worker sample budget.
No URL, source, message payload, binary token, or author function name is logged.

## GPU allocation headroom

The native GPU ledger remains a conservative storage reservation, not exact
VRAM. Larger ledger ceilings require a fresh process-private headroom check
before positive storage growth. The renderer leaves 1/8 of its selected process
limit, capped at 128 MiB, as emergency headroom. Both current profiles therefore
retain 128 MiB for non-GPU work. Reuse/retirement does not
require new headroom.
Unknown observations retain the old 64 MiB conservative allocation ceiling.

The cap avoids doubling the reserve when the user selects the 2 GiB graphics
profile. A High-quality fullscreen resize on 15 October 2026 recorded 43
allocation refusals with the former 256 MiB reserve and visible resize corruption.
The first refused 16,588,800-byte growth at 1,867,014,144 bytes of private commit,
which still leaves over 128 MiB below the hard Job limit after admission.
This changes the soft guard; the selected Job limit and GPU ledger stay enforced.

An allocation that fits the ledger but lacks measured private headroom gets one
bounded recovery attempt before refusal. The native owner finishes pending GL
work and asks DXGI to discard unused driver buffers, then samples private commit
again and applies the same headroom guard. Recovery does not clear author errors,
delete live objects, change bindings, or grant accounting credit. It is limited
to once per context every 250 ms. Admissions with sufficient headroom, ledger
failures, reuse, unknown observations, and diagnostic queries do not wait for
the GPU.
[DXGI Trim](https://learn.microsoft.com/windows/win32/api/dxgi1_3/nf-dxgi1_3-idxgidevice3-trim)
preserves rendering state but can make subsequent rendering more expensive, so
this is a last attempt under allocation pressure rather than a per-frame action.
Bounded diagnostics report attempts, cooldown skips, elapsed/max recovery time
and observed process-private drops; these
process-wide observations are not isolated driver allocation measurements.

This is admission protection, not a peak-memory guarantee: a driver or compiler
may commit memory asynchronously after an accepted operation. Pressure hints,
headroom checks and immutable worker envelopes address different parts of the
same budget. They do not prove that an arbitrary page will fit or render fully.

## Owner-thread stack boundary

The browser executable already reserves an 8 MiB main-thread stack; owner threads
and test executables can have different stack sizes. V8's pinned default recursion
allowance cannot safely be assumed to fit
every owner after Rust/Win32 frames and native callbacks are accounted for.
The embedder queries the actual current-thread stack bounds and retains 256 KiB
of native headroom, without increasing V8's pinned maximum JS stack allowance.
Unknown, invalid, overflowed, or too-small regions fail context initialization
with an actionable error instead of constructing an unsafe address threshold.
The checked threshold is installed both in creation constraints and through
V8's public `SetStackLimit` after each guarded isolate entry. Entry failure
still retires the watchdog generation and balances isolate exit. Pending
termination is not cleared by installing this boundary.

The threshold belongs to the isolate's owner thread for its full lifetime.
Contexts/agents are non-Send, no fibers or stack switching are supported, and
the isolate is disposed before that thread exits. Small-stack tests require
deep recursion to produce a catchable `RangeError`, then verify normal evaluation
and Promise jobs still work. This boundary does not diagnose an unrelated
native compiler overflow or enlarge a thread's OS stack.

References: [V8 resource constraints and pressure notifications](https://chromium.googlesource.com/v8/v8/+/refs/heads/main/include/v8-isolate.h),
[Windows process memory counters](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex),
and [Windows thread stack bounds](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getcurrentthreadstacklimits).
