# Breeze

[![CI](https://github.com/VictorZakharov/better-web-browser/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/VictorZakharov/better-web-browser/actions/workflows/ci.yml)

**A web browser for Windows with its own engine, written in Rust. It is not a Chromium, WebView2 or Gecko wrapper.** It opens real sites, plays video on Vimeo and live streams on Twitch, runs a 3D WebGPU game, and scores the same as Chrome and Firefox on Acid3.

![Last Stand, a 3D game, running on WebGPU in Breeze at 133 FPS](https://github.com/user-attachments/assets/18b98352-76cc-491a-b3bf-7fa856888559)

*[Last Stand](https://last-stand.cc/), a 3D browser game, running on WebGPU in Breeze.*

![Big Buck Bunny, an animated film, playing on Vimeo in Breeze](https://github.com/user-attachments/assets/cf2044a9-7209-452c-b800-630c6ebf41ce)

*[Big Buck Bunny](https://player.vimeo.com/video/1084537) playing on Vimeo in Breeze. © 2008 [Blender Foundation](https://www.bigbuckbunny.org/), [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/).*

### Real pages, next to Chrome

| | Breeze | Chrome |
| --- | --- | --- |
| [Last Stand](https://last-stand.cc/) | ![Last Stand in Breeze](https://github.com/user-attachments/assets/45245fe8-8f3c-48e5-b842-b531b5159971) | ![Last Stand in Chrome](https://github.com/user-attachments/assets/3df36cc1-6d4f-4648-ad80-be47547f1c97) |
| [Wikipedia](https://en.wikipedia.org/wiki/Aurora) | ![Wikipedia in Breeze](https://github.com/user-attachments/assets/36925c8d-c2ca-4f48-96a5-77f8a84aa0c6) | ![Wikipedia in Chrome](https://github.com/user-attachments/assets/3daad888-cbc1-4c06-8631-079ab9e49c62) |
| [The Rust Book](https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html) | ![The Rust Book in Breeze](https://github.com/user-attachments/assets/190621e7-2538-49eb-a05e-538ca137099f) | ![The Rust Book in Chrome](https://github.com/user-attachments/assets/d17b42e9-8081-4aba-a88c-5a415b3406fb) |

Taken on December 28, 2026 at the same page size, with Chrome 159. Wikipedia text and pictures are available under [CC BY-SA](https://creativecommons.org/licenses/by-sa/4.0/).

### How it compares with Chrome

| Test | Breeze | Chrome | Measured |
| --- | ---: | ---: | --- |
| [Acid3](docs/acid3.md), out of 100 (Firefox also gets 96) | **96** | 96 | Oct 25, [#315](https://github.com/VictorZakharov/better-web-browser/pull/315) |
| [html5test.co](https://html5test.co/), out of 588 | **568** | 579 | Dec 28 |
| WebGPU conformance cases that fail only in Breeze, out of 4,613 | **20** | – | Dec 23, [#332](https://github.com/VictorZakharov/better-web-browser/pull/332) |
| Last Stand, shooting, 144 Hz display | **96–113 FPS** | 143 FPS | Dec 23, [#332](https://github.com/VictorZakharov/better-web-browser/pull/332) |
| Last Stand, walking | **33–76 FPS** | 119 FPS | Dec 23, [#332](https://github.com/VictorZakharov/better-web-browser/pull/332) |
| Drawing 80 small pictures on a 1536 × 1536 canvas | **5 ms** | 2 ms | Dec 25, [#341](https://github.com/VictorZakharov/better-web-browser/pull/341) |
| Long Wikipedia article, until its side panel appears | **1.6–1.8 s** | 0.7 s | Nov 6, [#328](https://github.com/VictorZakharov/better-web-browser/pull/328) |

Both browsers ran hidden on the same PC. html5test mostly checks that a feature exists, not how well it works. The game ran at High quality while other programs kept the PC about 94% busy: two runs in Breeze, one in Chrome. The linked pull requests have the full results, including the slower ones.

### What to expect

- **Chrome is still faster**, and Breeze is not ready to be your everyday browser.
- **Some sites do not work yet.** GitHub opens and reads well, but a few details are missing, such as the counts on a pull request's tabs. The [support matrix](#support-matrix-and-current-limitations) lists what works and what is missing.
- **Video plays, with gaps.** Vimeo, DTube, and live streams on Twitch and Rumble play in H.264 and AAC. The chat beside a Twitch or Rumble stream stays empty, and a live stream can drop frames. Twitch streams start, but often pause to wait for data. YouTube opens, but it often asks you to sign in before it plays anything. Some other players, such as the Internet Archive's, do not start, and DRM video does not play.
- **There is no download yet.** You [build it from source](#run-it) on Windows 10 or 11.

### What is inside

Breeze has its own HTML and DOM, CSS, layout, painting, networking rules, forms, storage and browser window. It uses established libraries for some parts: V8 runs JavaScript, and ANGLE and `wgpu-core` drive the graphics card. Every tab runs in its own sandboxed process. More than 7,000 automated tests cover the code.

The name is provisional. It is kept in `src/branding.rs`, so it can change without touching engine code.

## Run it

You need:

- Windows 10 or 11, x64
- PowerShell 7
- Rust through rustup; the repository pins 1.95.0
- Visual Studio C++ build tools with the Windows SDK and the CMake component
- [LLVM](https://github.com/llvm/llvm-project/releases) 19 or later, with `LIBCLANG_PATH` set to its `bin` folder unless it is in `Program Files`

```powershell
./scripts/prepare-v8.ps1 -Profile release
./scripts/prepare-angle.ps1
./scripts/prepare-build-tools.ps1
./scripts/prepare-dxc.ps1 -Profile release
cargo build --release --locked --bin better-web-browser
./target/release/better-web-browser.exe
./target/release/better-web-browser.exe https://example.org/
```

The first build downloads the locked dependencies and a checksum-verified V8 library. While working on the code, `cargo run --profile performance` rebuilds faster; use `release` for anything you measure or share. [Build performance](docs/build-performance.md) has the details.

- **Your data:** cookies, `localStorage` and other saved site data go to `%LOCALAPPDATA%\Breeze`. Set `BREEZE_PROFILE_DIRECTORY` to an absolute path to use another folder.
- **Heavy 3D pages:** a tab may use 1 GiB of memory. For large games, choose **Options → Renderer: 6 GiB (3D workloads)** and restart Breeze.
- **Site compatibility:** **Options** can also make Breeze identify itself as Chrome or Firefox.
- **Reader:** a simplified view of the page. It is never turned on by itself.

## Built-in tools

- **Task manager** shows the browser and every tab with its CPU, memory, handles, uptime and state. **End process** stops a tab without touching the others.
- **F12** opens a diagnostics panel with frame times, renderer health and recent page, network, storage and console events. **Copy diagnostics** puts them on the clipboard for a bug report. It includes page addresses and script messages, so read it before you share it.

## Architecture

Pages run in sandboxed processes that cannot reach the network or your files. The browser process does that work for them, and checks what they ask for and what they send back:

<picture>
  <source media="(max-width: 600px)" srcset="docs/architecture/diagrams/processes-phone.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture/diagrams/processes-dark.svg">
  <img src="docs/architecture/diagrams/processes.svg" width="100%" alt="Diagram of the Breeze processes. The trusted browser process owns the network, user data, devices and the window. Below it, inside a Windows sandbox, are one page renderer and one media process per tab, one worker renderer per origin, and a capture process that starts after the user allows a camera or microphone. Every message between the browser and the sandbox is typed, limited in size and checked. The page renderer and its media process also share private pipes.">
</picture>

This is how one page gets from its address to the screen:

<picture>
  <source media="(max-width: 600px)" srcset="docs/architecture/diagrams/page-load-phone.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture/diagrams/page-load-dark.svg">
  <img src="docs/architecture/diagrams/page-load.svg" width="100%" alt="Diagram of a page load in eight steps. In the browser process: 1 address, 2 fetch. In the sandboxed page renderer: 3 parse, 4 style, 5 layout, 6 paint list. Back in the browser process: 7 check, 8 draw. Styles, scripts, fonts and images use the same fetch step. User input goes to JavaScript in the renderer, which changes the DOM and leads to a new frame.">
</picture>

WebGL and WebGPU canvases can skip copying pixels between processes: the renderer shares a texture and the browser copies it on the graphics card.

More detail:

- [Processes, threat model and messages](docs/architecture/0001-renderer-process-boundary.md)
- [Cookies, storage and streaming Fetch](docs/architecture/0004-browser-state-and-fetch-broker.md), and the [Fetch pipeline](docs/fetch-pipeline.md)
- [Text and fonts](docs/architecture/0003-lean-renderer-text-pipeline.md)
- [Media process](docs/architecture/0007-restricted-media-process.md)
- [Limits on hostile input, and fuzzing](docs/security-and-fuzzing.md)
- [Crate layout](docs/crate-layout.md)
- [All architecture decisions](docs/architecture/README.md)

## Verification

```powershell
./scripts/prepare-v8.ps1 -Profile debug
./scripts/prepare-angle.ps1
./scripts/prepare-build-tools.ps1
cargo test --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --all -- --check
./scripts/check-source-size.ps1
./scripts/check-function-complexity.ps1
./scripts/run-fuzz-smoke.ps1
```

- Run the tests as your normal Windows user. The sandbox tests need that user's AppContainer profile.
- `./scripts/run-impacted-tests.ps1` picks the tests for what you changed; add `-Final -Run` for the full check before a pull request.
- CI only checks source, format, dependencies and a small hidden-browser smoke test. The full suites run locally.

### Web standards tests

| Suite | Selected | Run it |
| --- | --- | --- |
| [Web Platform Tests](tests/wpt/README.md) | 583 files | `./scripts/run-wpt.ps1 -WptRoot ../wpt` |
| [Khronos WebGL](docs/webgl-lifecycle-and-extensions.md#verification-and-upstream-provenance) | 74 files | the same script with `-Manifest tests/webgl/khronos-manifest.json` and its own checkout |
| [HTML parser](tests/html-parser/README.md) | in the repository | `cargo test --test html_parser_conformance` |

Get the first suite with `./scripts/checkout-wpt.ps1 -Destination ../wpt`. These are chosen tests that must all pass. They guard against regressions and are not a score for the whole web platform.

### Screenshots and measurements

This opens a page in a hidden Breeze and saves a picture and a JSON report:

```powershell
.\scripts\run-hidden-benchmark.ps1 `
  -Url https://example.org/ `
  -Output result.json `
  -Screenshot result.png
```

This compares Breeze with hidden Chrome on a set of local test pages. It needs Chrome and the .NET 8 SDK:

```powershell
.\benchmarks\run-alpha.ps1 -Iterations 3
```

The [benchmark guide](benchmarks/README.md) covers scrolling, input, filmstrips and how to read the results.

## Support matrix and current limitations

Most features work in part. "Missing" lists the main gaps, and the linked pages have the full ones.

**Do not use Breeze for banking, email or anything else sensitive.** It has had no security audit.

### Browser

| Area | Works | Missing |
| --- | --- | --- |
| Platform | Windows 10 and 11, x64 | macOS, Linux |
| Tabs and windows | Several windows, drag between windows, tab search, reopening closed tabs, [history](docs/history-traversal.md), usual shortcuts | Tabs after a restart, find in page, page zoom, printing, bookmarks |
| Downloads | – | Saving files |
| Sandbox | One [sandboxed process](docs/architecture/0001-renderer-process-boundary.md) per tab; a crash or hang stays in its tab | A separate process per site |
| [Accessibility](docs/accessibility.md) | Page and browser controls through Windows UI Automation | Full ARIA coverage, rich text, live regions |
| Search | DuckDuckGo from the address bar | Google may answer with a robot check |

### Pages and styles

| Area | Works | Missing |
| --- | --- | --- |
| HTML and DOM | HTML5 parsing as the page arrives, [Shadow DOM](docs/declarative-shadow-dom.md), [custom elements](docs/scoped-custom-elements.md), [popovers](docs/popover-api.md) | Customized built-in elements |
| [Embedded frames](docs/iframe-browsing-contexts.md) | Scripts, drawing, input, messages between frames | Saved cookies and storage, media, POST forms |
| CSS | Flex, grid, tables, floats, [layers](docs/css-cascade-layers.md), [nesting](docs/css-nesting-selectors.md), [`@scope`, media and feature queries](docs/css-conditional-scope.md), [math functions](docs/css-math-functions.md) | Container queries, vertical text; [layout gaps](docs/layout-standards.md) |
| Animation | [CSS animations](docs/css-animations.md), [transitions](docs/css-transitions.md), Web Animations | Animated pseudo-elements, scroll-driven animation, general 3D interpolation |
| Images | PNG, JPEG, GIF, WebP, [AVIF, JPEG XL](docs/modern-images-and-bitmaps.md), SVG | Animated GIF and WebP in `<img>`, HDR |
| Fonts | [Web fonts](docs/font-loading-readiness.md), shaping, OpenType features | Variable font axes |
| Forms and input | Common controls, [validation](docs/form-control-validation.md), GET and POST, [file upload](docs/file-upload.md) | Default look of some controls, `beforeinput` for paste and IME, selecting page text |

### Scripts, network and storage

| Area | Works | Missing |
| --- | --- | --- |
| JavaScript | V8 with WebAssembly, [modules](docs/dynamic-modules.md), [import maps](docs/import-maps.md) | JSON and CSS modules, `import()` in workers |
| Workers | Dedicated, [shared and service workers](docs/service-workers.md), offline pages | Push, background sync |
| [Fetch and XHR](docs/progressive-fetch.md) | Streaming responses, CORS, cancellation, [keepalive](docs/fetch-keepalive.md) | Streaming uploads |
| Live connections | [WebSocket](docs/html5test-websocket-indexeddb-forms.md), [EventSource](docs/html5test-eventsource-scroll.md), [WebRTC](docs/webrtc.md) calls (H.264, Opus) and data channels | WebSocket compression; VP8, VP9 and AV1 calls; TURN over TCP |
| Storage | Cookies, [Web Storage](docs/web-storage.md), IndexedDB, [CacheStorage](docs/cache-storage.md) | Partitioned storage, a page for clearing site data, `storage.persist()` |
| [Content security policy](docs/html-media-hints-csp.md) | Script, resource and worker rules, Trusted Types | Report-only mode, style hashes |
| [Web Crypto](docs/html5test-indexes-crypto-media.md) | Hashes, HMAC, AES, ECDH, ECDSA, RSA | Other algorithms |

### Graphics and media

| Area | Works | Missing |
| --- | --- | --- |
| [Canvas 2D](docs/canvas-owned-compositing.md) | Paths, text, filters, `OffscreenCanvas`, PNG, JPEG and WebP export | Pixel-exact match with Chrome |
| [WebGL 1](docs/webgl-backend.md) and [2](docs/webgl2-foundations.md) | Hardware or software drawing, in pages and workers | Antialiasing in WebGL 1, full conformance |
| [WebGPU](docs/webgpu.md) | Direct3D 12, in pages and workers | Embedded frames, timestamp queries, `shader-f16`, subgroups |
| [WebXR](docs/webxr.md) | 3D scenes inside a page | Headsets |
| Video | H.264 in MP4, streaming through Media Source, captions | VP8 and VP9, DRM, picture-in-picture; [YouTube is unreliable](docs/media-source-seeking.md) |
| [Audio](docs/encoded-audio-containers.md) | MP3, AAC, FLAC, WAV, Vorbis, Opus; [Web Audio](docs/web-audio.md) | `AudioWorklet` |
| WebCodecs | [Audio](docs/webcodecs-audio.md), [AV1 decoding](docs/webcodecs-video.md), [image decoding](docs/image-decoder-and-video-frame.md) | Video encoding, hardware decoding |
| [Camera, microphone, screen](docs/media-capture.md) | Capture, [audio recording](docs/audio-codecs-and-recording.md) | Video recording, capture in embedded frames, computer sound |

### Devices and system

Pages in embedded frames cannot use most of these yet. Passkeys, Bluetooth and USB have only been tested with simulated devices.

| Area | Works | Missing |
| --- | --- | --- |
| [Passkeys](docs/web-authentication.md) | Windows Hello, phones and security keys through the Windows prompt | Autofill, saved passwords |
| [Bluetooth and USB](docs/web-devices.md) | Bluetooth Low Energy and WinUSB devices you choose | Isochronous USB, permissions after a restart |
| Speech | [Recognition](docs/speech-recognition.md) on this computer, [synthesis](docs/web-speech-synthesis.md) with Windows voices | Phrase hints |
| [Location](docs/geolocation.md), [sensors](docs/sensors.md), gamepads | Windows location and sensors, XInput controllers | Other gamepads, vibration |
| [Clipboard](docs/async-clipboard.md) | Text | Images and rich content |
| [Notifications](docs/notifications.md), [wake lock](docs/screen-wake-lock.md) | Windows notifications, keeping the screen on | Notifications from service workers |

The [docs folder](docs) describes each feature, its limits and past measurements. Packaging is covered in the [release notes](docs/technical-alpha-release.md).

## License

Breeze is available under the MIT License. [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) lists the locked third-party dependencies and their licenses. Material used only for development is listed in [docs/development-third-party.md](docs/development-third-party.md).
