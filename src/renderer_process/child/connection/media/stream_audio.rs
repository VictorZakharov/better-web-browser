//! The sound of streams that play in audio and video elements. All of it becomes one voice of
//! the media process, beside the one that belongs to the page's `AudioContext`.

use super::*;
use crate::media_process::MediaClient;
use crate::media_protocol::{GraphPcmFormat, GraphPcmHealth, GraphPcmStatus};
use std::collections::{HashMap, VecDeque};
use std::sync::{Condvar, MutexGuard};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
/// 10 ms, the smallest step of the output.
const CHUNK_FRAMES: usize = 480;
/// What the device has at most, so that sound stays close to the picture.
const MAX_AHEAD_FRAMES: u64 = 4 * CHUNK_FRAMES as u64;
/// What a source gathers before it starts, against packets that come unevenly.
const START_FRAMES: usize = 40 * RATE as usize / 1_000;
/// A source with more than this is behind and skips ahead.
const MAX_FRAMES: usize = 200 * RATE as usize / 1_000;
const IDLE: Duration = Duration::from_secs(1);
const FORMAT: GraphPcmFormat = GraphPcmFormat {
    sample_rate: RATE,
    channels: 2,
};

#[derive(Default)]
struct Source {
    frames: VecDeque<[f32; 2]>,
    started: bool,
    gain: f32,
    /// Where the next output frame lies in the coming input, in parts of `RATE` for each frame.
    position: u64,
    last: [f32; 2],
}

impl Source {
    fn push(&mut self, gain: f32, rate: u32, channels: u32, bytes: &[u8]) {
        self.gain = gain;
        let channels = channels.clamp(1, 2) as usize;
        let input: Vec<[f32; 2]> = bytes
            .chunks_exact(channels * 2)
            .map(|frame| {
                let value = |channel: usize| {
                    f32::from(i16::from_le_bytes([
                        frame[channel * 2],
                        frame[channel * 2 + 1],
                    ]))
                };
                [value(0), value(channels - 1)]
            })
            .collect();
        let Some(last) = input.last().copied() else {
            return;
        };
        let whole = u64::from(RATE);
        let end = input.len() as u64 * whole;
        while self.position < end {
            let index = (self.position / whole) as usize;
            let part = (self.position % whole) as f32 / RATE as f32;
            let before = index.checked_sub(1).map_or(self.last, |index| input[index]);
            let after = input[index];
            self.frames
                .push_back([0, 1].map(|side| before[side] * (1.0 - part) + after[side] * part));
            self.position += u64::from(rate.max(1));
        }
        self.position -= end;
        self.last = last;
        if self.frames.len() > MAX_FRAMES {
            self.frames.drain(..self.frames.len() - START_FRAMES);
        }
        self.started |= self.frames.len() >= START_FRAMES;
    }

    fn mix(&mut self, output: &mut [[f32; 2]]) {
        if !self.started {
            return;
        }
        for output in output {
            let Some(frame) = self.frames.pop_front() else {
                self.started = false;
                return;
            };
            output[0] += frame[0] * self.gain;
            output[1] += frame[1] * self.gain;
        }
    }
}

#[derive(Default)]
struct Mix {
    sources: HashMap<u64, Source>,
    stopped: bool,
}

impl Mix {
    fn is_playing(&self) -> bool {
        self.sources.values().any(|source| source.started)
    }

    fn chunk(&mut self) -> Vec<u8> {
        let mut frames = [[0.0; 2]; CHUNK_FRAMES];
        for source in self.sources.values_mut() {
            source.mix(&mut frames);
        }
        let samples = frames.iter().flatten();
        samples
            .flat_map(|sample| (sample.round() as i16).to_le_bytes())
            .collect()
    }
}

type Shared = Arc<(Mutex<Mix>, Condvar)>;

pub(super) struct StreamAudio(Shared);

impl StreamAudio {
    fn new(client: Arc<Mutex<MediaClient>>, document: u64) -> std::io::Result<Self> {
        let shared = Shared::default();
        let own = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("breeze-stream-audio".into())
            .spawn(move || run(&client, document, &own))?;
        Ok(Self(shared))
    }

    fn change(&self, change: impl FnOnce(&mut Mix)) {
        let (mix, wake) = &*self.0;
        change(&mut mix.lock().unwrap_or_else(|poison| poison.into_inner()));
        wake.notify_one();
    }
}

impl Drop for StreamAudio {
    fn drop(&mut self) {
        self.change(|mix| mix.stopped = true);
    }
}

fn run(client: &Mutex<MediaClient>, document: u64, shared: &Shared) {
    while wait_until_playing(shared) && feed(client, document, shared) {
        if let Ok(mut client) = client.lock() {
            let _ = client.close_stream_pcm(document);
        }
    }
}

fn lock_mix(mix: &Mutex<Mix>) -> MutexGuard<'_, Mix> {
    mix.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Returns false once the document stopped.
fn wait_until_playing(shared: &Shared) -> bool {
    let (mix, wake) = &**shared;
    let mut state = lock_mix(mix);
    while !state.stopped && !state.is_playing() {
        state = wake
            .wait(state)
            .unwrap_or_else(|poison| poison.into_inner());
    }
    !state.stopped
}

/// Supplies PCM until nothing was heard for a while. Returns false if the client is gone.
fn feed(client: &Mutex<MediaClient>, document: u64, shared: &Shared) -> bool {
    let mut heard = Instant::now();
    let mut chunk = None;
    loop {
        let pcm = {
            let mut state = lock_mix(&shared.0);
            if state.is_playing() {
                heard = Instant::now();
            }
            if state.stopped || heard.elapsed() > IDLE {
                return true;
            }
            chunk.take().unwrap_or_else(|| state.chunk())
        };
        match queue(client, document, &pcm) {
            Some((GraphPcmStatus::Accepted, health)) if ahead(health) < MAX_AHEAD_FRAMES => {}
            Some((GraphPcmStatus::Accepted, _)) => std::thread::sleep(Duration::from_millis(5)),
            Some((GraphPcmStatus::Backpressure, _)) => {
                chunk = Some(pcm);
                std::thread::sleep(Duration::from_millis(3));
            }
            // There is no device now. Another may come.
            Some((GraphPcmStatus::Rejected, _)) => std::thread::sleep(IDLE),
            None => return false,
        }
    }
}

fn ahead(health: GraphPcmHealth) -> u64 {
    health.submitted_frames.saturating_sub(health.played_frames)
}

fn queue(
    client: &Mutex<MediaClient>,
    document: u64,
    pcm: &[u8],
) -> Option<(GraphPcmStatus, GraphPcmHealth)> {
    let mut client = client.lock().ok()?;
    client.queue_stream_pcm(document, FORMAT, pcm.to_vec()).ok()
}

impl ChildConnection {
    /// Plays a packet of the track `id`. A gain of zero ends its sound at once.
    pub(in crate::renderer_process::child) fn play_stream_audio(
        &mut self,
        document: DocumentId,
        id: u64,
        gain: f32,
        (rate, channels): (u32, u32),
        bytes: &[u8],
    ) {
        let Some(media) = self.media.as_mut() else {
            return;
        };
        if media.stream_audio.is_none() {
            if gain == 0.0 {
                return;
            }
            media.stream_audio = StreamAudio::new(Arc::clone(&media.client), document.get()).ok();
        }
        let Some(audio) = &media.stream_audio else {
            return;
        };
        audio.change(|mix| {
            if gain == 0.0 {
                mix.sources.remove(&id);
            } else {
                let source = mix.sources.entry(id).or_default();
                source.push(gain, rate, channels, bytes);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(value: i16, frames: usize, channels: usize) -> Vec<u8> {
        value.to_le_bytes().repeat(frames * channels)
    }

    fn samples(chunk: &[u8]) -> Vec<i16> {
        let pairs = chunk.chunks_exact(2);
        pairs
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect()
    }

    #[test]
    fn sources_start_with_a_reserve_and_add_up() {
        let mut mix = Mix::default();
        let push = |mix: &mut Mix, id, gain, value, frames| {
            let source = mix.sources.entry(id).or_default();
            source.push(gain, RATE, 1, &packet(value, frames, 1));
        };
        push(&mut mix, 1, 1.0, 1_000, 960);
        assert!(!mix.is_playing());
        push(&mut mix, 1, 1.0, 1_000, 960);
        push(&mut mix, 2, 0.5, 30_000, 1_920);
        // Sound begins from silence.
        assert!(
            samples(&mix.chunk())[2..]
                .iter()
                .all(|sample| *sample == 16_000)
        );
        push(&mut mix, 1, 2.0, 30_000, 960);
        for _ in 0..4 {
            mix.chunk();
        }
        // The first source has some left, the other one is over; loud sound is cut off.
        assert_eq!(samples(&mix.chunk())[0], i16::MAX);
        assert!(!mix.sources[&2].started);
        mix.chunk();
        assert!(!mix.is_playing());
    }

    #[test]
    fn other_rates_last_as_long_and_a_late_source_catches_up() {
        let mut source = Source::default();
        for _ in 0..6 {
            source.push(1.0, 8_000, 1, &packet(500, 160, 1));
        }
        assert_eq!(source.frames.len(), 6 * 960);
        for _ in 0..6 {
            source.push(1.0, RATE, 2, &packet(500, 960, 2));
        }
        assert!(source.frames.len() <= MAX_FRAMES);
        assert!(source.frames.len() >= START_FRAMES);
    }
}
