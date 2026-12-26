# Speech recognition on Windows

Secure top-level documents can turn speech into words through `SpeechRecognition`, following the
[Web Speech API](https://webaudio.github.io/web-speech-api/#speechreco-section). The older names
with the `webkit` prefix name the same interfaces.

## Where the sound goes

Breeze uses the desktop recogniser that comes with Windows (SAPI 5), so **no sound leaves the
computer**. It runs in the browser process on a thread per session. The page's process sends it the
sound of a track, mixed to one channel, ten times a second.

- `start()` opens the microphone the way `getUserMedia()` does, with the same question to the user,
  and lets it go when recognition ends.
- `start(track)` listens to a track that the page already has, for example of a remote peer, and
  asks nothing.
- What a page plays never trains the user's speech profile: adaptation is switched off.
- At most four sessions listen at a time. A session ends with its tab or document.
- Recognition gives up with `no-speech` after eight seconds of sound without a word.

## Languages

Breeze understands the languages whose speech recognition is installed in the settings of Windows.
A page that asks for `en-GB` on a computer with only `en-US` gets `en-US`; one that asks for a
language that is not there gets `language-not-supported`. `SpeechRecognition.available()` tells
beforehand. `install()` installs nothing, and answers whether the languages are already there.

## Not implemented

- The `phrases` that bias recognition towards certain words. Grammars exist because older pages
  make them, and have no effect, as in other browsers.
- Embedded documents, which get `not-allowed`.

The recogniser is older than the ones that work on servers, and makes more mistakes.

## Checks

A voice of Windows speaks into memory and the recogniser has to understand it; nothing is played
and no microphone is opened. Further tests cover the order of the events, refusals, the change of
sampling rates, bounds, and that the microphone is let go. Speaking into a real microphone is a
manual check.
