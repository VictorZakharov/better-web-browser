# WebXR in a page

Secure documents have `navigator.xr`, following the [WebXR Device API](https://immersive-web.github.io/webxr/),
with sessions of the kind `inline`: scenes that a page draws in its own canvas, with the views,
projections and animation frames of WebXR. That is what a computer without a headset can do, and what
pages use before they offer a button for a headset.

- `isSessionSupported()` answers `true` for `inline` only. Asking for `immersive-vr` or
  `immersive-ar` fails with `NotSupportedError`, because **Breeze supports no headsets**.
- The viewer rests at the origin of the `viewer` reference space. A page moves the camera with
  `getOffsetReferenceSpace()`. The other spaces need a sensor and are refused.
- `XRWebGLLayer` draws into the canvas of a WebGL or WebGL 2 context. It has no framebuffer of its
  own, as the specification asks of inline sessions.
- Frames come with those of the page, and only while the session has a layer.

There are no input sources: an inline session gets ordinary pointer events. Headset interfaces such
as hands, layers and hit tests do not exist, so pages can tell.

A test draws a scene through a session inside the sandboxed renderer and checks its pixels from
several positions of the viewer.
