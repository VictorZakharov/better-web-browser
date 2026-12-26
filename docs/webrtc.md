# WebRTC

Breeze implements `RTCPeerConnection`, data channels, and audio and video over them. This page says who does what, what a page may learn, and what is missing.

## Who does what

| Part | Where | Work |
| --- | --- | --- |
| `crates/webrtc` | renderer | Session descriptions ([JSEP](https://www.rfc-editor.org/rfc/rfc9429)), candidates, STUN and TURN, and the connection itself. It performs no I/O and reads no clock: the caller passes datagrams and times. |
| [str0m](https://github.com/algesten/str0m) | below that crate | ICE checks, DTLS, SRTP and SCTP, with ciphers from Windows CNG. Its version is pinned exactly. Its own description handling is not used, because it cannot represent everything JSEP asks for. |
| `src/engine/script/network/peer_connections` | renderer | One set of connections per document, the calls of script, Opus and G.711, and the choice of picture sizes and bit rates. |
| `src/engine/script/bootstrap/rtc_*.js` | renderer | The interfaces. They mirror what the host reports, in the order in which it happened. |
| `src/windows_app/peer_sockets` | browser process | UDP sockets, name lookups and the names that stand for addresses. |
| media process | contained | H.264 encoding and decoding with Media Foundation, and the voice that plays received sound. |

A renderer has no network access. It asks the browser process to open sockets for a connection and to send datagrams from them, and the browser process decides about every datagram.

## What the browser process allows

- A page can reach other machines only as an ICE agent would: until an address answers a connectivity check correctly, only STUN messages go to it, at most 200 a second and to at most 512 addresses for each connection. This keeps a page from scanning or flooding a network with datagrams of its choice.
- Ports below 1024 are refused, except 53, 80 and 443, which TURN servers use. Multicast and broadcast addresses are refused, and so is loopback, except in hidden test runs.
- Only the addresses of the default route are used. Unless the page may already use the camera, microphone or screen, it learns a random `.local` name instead of the address ([mDNS candidates](https://datatracker.ietf.org/doc/html/draft-ietf-mmusic-mdns-ice-candidates)). Breeze answers for these names on the local network while the connection exists.
- Hidden test runs use loopback alone, so they never cause a firewall question.
- A document has at most 64 connections with sockets, and the browser 128. All of them close with the document.

## Media

Sound is Opus, PCMU or PCMA. Lost Opus packets of up to 120 ms are concealed. Pictures are H.264 baseline up to level 4, which every current browser takes. A picture larger than the other side's level is reduced before it is encoded, and so is one with `scaleResolutionDownBy`. The bit rate follows the size of the picture, `maxBitrate`, and the estimate of what the path carries. `maxFramerate` applies up to 30 pictures a second. A decoder that lost something waits for a key frame and asks for one.

Received tracks use the path of captured ones, so they work in `<video>` and `<audio>` through `srcObject`, in `MediaStreamAudioSourceNode`, in `MediaRecorder`, and as the source of another sender.

All streams that play in elements share one output voice beside the one of the page's `AudioContext`. A stream is heard when its element plays, is not muted, and the user has interacted with the page or lets it capture.

## What is missing

- Media in child frames: connections and data channels work there, but sound and pictures reach only the top document.
- VP8, VP9 and AV1. A call with a side that offers no H.264 has sound only.
- TURN over TCP or TLS. Such servers are accepted in the configuration and not used.
- Simulcast, `RTCDTMFSender`, encoded transforms, contributing sources, and `getRemoteCertificates()`, which returns an empty list.
- Statistics for single streams. `getStats()` reports the connection, transport, certificate and data channels.
- Empty data channel messages are not sent, because the SCTP library below cannot send them.
- Echo cancellation. With loudspeakers the other side can hear itself.

## Tests

`cargo test -p breeze-webrtc --lib` connects two peers over a simulated network with a simulated clock, including loss of the path, restarts, relays and hostile datagrams. The browser's library tests run two connections in one page, with the test in the place of the browser and media processes (`peer_connections`), and code real pictures with Media Foundation (`live_video`). The browser binary's tests cover the socket policy (`peer_sockets`).
