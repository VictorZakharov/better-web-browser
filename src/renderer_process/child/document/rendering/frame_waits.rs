//! Skipped rendering opportunities while a document streams in and resources arrive.
//
// HTML lets a user agent skip rendering opportunities. Each frame of a long, growing document
// restyles and lays out the parsed content again: presenting after every network chunk and
// image of a large article made parsing take 5 s instead of 0.5 s, and its images arrived over
// seconds. After the first frame of a document whose input is still streaming in, the next
// checkpoint frame therefore waits until the input ends, stalls for `PARSER_STALL`, or
// `MAX_PARSER_FRAME_DELAY` has passed; WebKit likewise delays layouts while parsing. A parser
// waiting for a blocking script makes no progress, so its frame does not wait (the caller
// passes no streaming input then). Arrived resources need a frame sooner: such a checkpoint,
// and after parsing one that only installs resources, waits until `FRAME_SPACING` times the
// last frame's style and layout time has passed, though not ahead of input that keeps flowing:
// a document's bytes are cheap to parse and the page's scripts wait for them. Until the load
// event, script tasks follow each other closely, and laying out after every one of them
// (jQuery's ready chain alone is dozens of timers) takes far longer than the tasks do, so a frame
// after script work waits for as long as the last frame took when that was at least
// `HEAVY_FRAME`, or while further tasks are already due, for up to `MAX_PARSER_FRAME_DELAY`
// after the last frame; cheaper frames never wait. Once loaded, script-driven frames never wait, so
// animations keep their rate. The exception is a page that feeds a media player: a live stream
// takes several tasks for each piece of sound, and when every task was followed by a frame of
// 200 ms, playback ran out of data again and again. There, a frame of at least
// `COSTLY_WHILE_FEEDING` waits for the same spacing as arrived images. The video has its own path to the screen. Input and viewport changes present through their
// own paths and never wait.
// https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
use std::time::{Duration, Instant};

const FRAME_SPACING: u32 = 2;
const MIN_FRAME_SPACING: Duration = Duration::from_millis(50);
const PARSER_STALL: Duration = Duration::from_millis(250);
const MAX_PARSER_FRAME_DELAY: Duration = Duration::from_secs(1);
const RESOURCE_INPUT_QUIET: Duration = Duration::from_millis(50);
const HEAVY_FRAME: Duration = Duration::from_millis(50);
/// Half of a 60 Hz frame. Building and sending the display list costs about as much again, so a
/// page with such frames does not reach 60 a second anyway.
const COSTLY_WHILE_FEEDING: Duration = Duration::from_millis(8);

/// What a rendering checkpoint would present.
#[derive(Clone, Copy)]
pub(in crate::renderer_process::child::document) struct FrameArrivals {
    /// Images, fonts or stylesheets arrived since the last frame.
    pub(in crate::renderer_process::child::document) resources: bool,
    /// Nothing else needs a frame: no script, media, scroll or observer work.
    pub(in crate::renderer_process::child::document) only: bool,
    /// Script tasks are due now, so the page is still changing.
    pub(in crate::renderer_process::child::document) tasks_ready: bool,
}

/// How far the document's load has come.
#[derive(Clone, Copy)]
pub(super) enum LoadPhase {
    /// The parser last received streamed input at this time, and more is expected.
    Streaming(Instant),
    /// The load event has not fired yet.
    Loading,
    Loaded,
    /// Loaded, and script is appending to a media source.
    FeedingMedia,
}

/// How much longer a checkpoint at `now` skips its frame, given when the last frame was
/// presented and what its style and layout cost. `None` presents now.
pub(super) fn remaining(
    now: Instant,
    (presented, cost): (Instant, Duration),
    load: LoadPhase,
    arrivals: FrameArrivals,
) -> Option<Duration> {
    let remaining = |wait: Duration, since: Instant| {
        wait.checked_sub(now.saturating_duration_since(since))
            .filter(|remaining| !remaining.is_zero())
    };
    let spacing = remaining((cost * FRAME_SPACING).max(MIN_FRAME_SPACING), presented);
    match load {
        // Arrived images and fonts show up as soon as the spacing allows, not only after
        // the whole document has streamed in.
        LoadPhase::Streaming(input) if arrivals.resources => {
            let flowing = remaining(MAX_PARSER_FRAME_DELAY, presented)
                .and(remaining(RESOURCE_INPUT_QUIET, input));
            spacing.max(flowing)
        }
        LoadPhase::Streaming(input) => {
            Some(remaining(MAX_PARSER_FRAME_DELAY, presented)?.min(remaining(PARSER_STALL, input)?))
        }
        _ if arrivals.resources && arrivals.only => spacing,
        // A page that is still running its tasks finishes them first, for up to a second.
        LoadPhase::Loading if cost >= HEAVY_FRAME && arrivals.tasks_ready => {
            remaining(MAX_PARSER_FRAME_DELAY, presented)
        }
        LoadPhase::Loading if cost >= HEAVY_FRAME => remaining(cost, presented),
        LoadPhase::Loading => None,
        LoadPhase::FeedingMedia if cost >= COSTLY_WHILE_FEEDING => spacing,
        LoadPhase::FeedingMedia | LoadPhase::Loaded => None,
    }
}

#[cfg(test)]
mod tests;
