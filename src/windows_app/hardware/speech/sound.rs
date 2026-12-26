//! The sound of one session on its way to the recogniser, which pulls it at its own pace.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use windows::Win32::Foundation::{E_NOTIMPL, E_POINTER, S_OK};
use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX};
use windows::Win32::Media::Speech::{ISpStreamFormat, ISpStreamFormat_Impl};
use windows::Win32::System::Com::{
    CoTaskMemAlloc, ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG,
    STGC, STGTY_STREAM, STREAM_SEEK,
};
use windows::core::{GUID, HRESULT, Ref, Result, implement};

/// The rate that the recogniser wants.
pub(super) const RATE: u32 = 16_000;
const BYTES_PER_SAMPLE: usize = 2;
/// Half a minute, which only a recogniser that has stopped working leaves behind.
const MAX_WAITING_SAMPLES: usize = 30 * RATE as usize;
/// SPDFID_WaveFormatEx of the Windows SDK.
pub(super) const WAVE_FORMAT: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

pub(super) fn format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * BYTES_PER_SAMPLE as u32,
        nBlockAlign: BYTES_PER_SAMPLE as u16,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

#[derive(Default)]
pub(super) struct Sound {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    waiting: VecDeque<i16>,
    resampler: Resampler,
    /// How many samples the recogniser has had.
    taken: u64,
    finished: bool,
    abandoned: bool,
}

impl Sound {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether there was room for it. `bytes` are samples of 16 bits.
    pub(super) fn add(&self, rate: u32, bytes: &[u8]) -> bool {
        let mut state = self.state();
        if state.finished {
            return true;
        }
        if state.waiting.len() > MAX_WAITING_SAMPLES {
            return false;
        }
        let State {
            waiting, resampler, ..
        } = &mut *state;
        let samples = bytes
            .chunks_exact(BYTES_PER_SAMPLE)
            .map(|sample| i16::from_le_bytes([sample[0], sample[1]]));
        resampler.convert(rate, samples, waiting);
        self.changed.notify_all();
        true
    }

    /// The recogniser gets what is left, and then the end.
    pub(super) fn finish(&self) {
        self.state().finished = true;
        self.changed.notify_all();
    }

    /// Nobody waits for the outcome any more.
    pub(super) fn abandon(&self) {
        let mut state = self.state();
        state.finished = true;
        state.abandoned = true;
        state.waiting.clear();
        self.changed.notify_all();
    }

    pub(super) fn is_abandoned(&self) -> bool {
        self.state().abandoned
    }

    pub(super) fn is_finished(&self) -> bool {
        self.state().finished
    }

    /// How long the recogniser has listened, in seconds of sound.
    pub(super) fn heard_seconds(&self) -> u64 {
        self.state().taken / u64::from(RATE)
    }

    /// Waits until there is enough, or no more to come.
    fn take(&self, count: usize) -> Vec<i16> {
        let mut state = self.state();
        while state.waiting.len() < count && !state.finished {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        let count = count.min(state.waiting.len());
        state.taken += count as u64;
        state.waiting.drain(..count).collect()
    }
}

/// Changes the rate by averaging over the time of each new sample, which also takes out most of
/// what the new rate cannot hold.
#[derive(Default)]
struct Resampler {
    rate: u32,
    sum: i64,
    /// How much of the new sample is filled, in parts of `rate`.
    filled: u32,
}

impl Resampler {
    fn convert(
        &mut self,
        rate: u32,
        samples: impl Iterator<Item = i16>,
        output: &mut VecDeque<i16>,
    ) {
        if self.rate != rate {
            *self = Self {
                rate,
                ..Self::default()
            };
        }
        for sample in samples {
            let mut left = RATE;
            while left > 0 {
                let part = left.min(rate - self.filled);
                self.sum += i64::from(sample) * i64::from(part);
                self.filled += part;
                left -= part;
                if self.filled == rate {
                    output.push_back((self.sum / i64::from(rate)) as i16);
                    self.sum = 0;
                    self.filled = 0;
                }
            }
        }
    }
}

/// How the recogniser sees the sound: as a stream that cannot be rewound.
#[implement(ISpStreamFormat)]
pub(super) struct SoundStream(pub(super) Arc<Sound>);

impl ISequentialStream_Impl for SoundStream_Impl {
    fn Read(&self, target: *mut c_void, bytes: u32, read: *mut u32) -> HRESULT {
        if target.is_null() {
            return E_POINTER;
        }
        let samples = self.0.take(bytes as usize / BYTES_PER_SAMPLE);
        let length = samples.len() * BYTES_PER_SAMPLE;
        // The caller owns `bytes` bytes at `target`, and `length` is no more than that.
        unsafe {
            std::ptr::copy_nonoverlapping(samples.as_ptr().cast::<u8>(), target.cast(), length);
            if !read.is_null() {
                *read = length as u32;
            }
        }
        S_OK
    }

    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for SoundStream_Impl {
    /// Answers only where the stream is, which is all that the recogniser asks.
    fn Seek(&self, _: i64, _: STREAM_SEEK, position: *mut u64) -> Result<()> {
        if !position.is_null() {
            let taken = self.0.state().taken;
            unsafe { *position = taken * BYTES_PER_SAMPLE as u64 };
        }
        Ok(())
    }

    fn SetSize(&self, _: u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn CopyTo(&self, _: Ref<'_, IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Commit(&self, _: &STGC) -> Result<()> {
        Ok(())
    }

    fn Revert(&self) -> Result<()> {
        Ok(())
    }

    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Stat(&self, status: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        if status.is_null() {
            return Err(E_POINTER.into());
        }
        let stream = STATSTG {
            r#type: STGTY_STREAM.0 as u32,
            ..Default::default()
        };
        // The memory need not hold a value yet.
        unsafe { status.write(stream) };
        Ok(())
    }

    fn Clone(&self) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

impl ISpStreamFormat_Impl for SoundStream_Impl {
    fn GetFormat(&self, id: *const GUID) -> Result<*mut WAVEFORMATEX> {
        if id.is_null() {
            return Err(E_POINTER.into());
        }
        // The caller frees the description. The binding takes `id` for an input, but it is one
        // of the two results.
        // https://learn.microsoft.com/en-us/previous-versions/windows/desktop/ms718580(v=vs.85)
        unsafe {
            let description = CoTaskMemAlloc(size_of::<WAVEFORMATEX>()).cast::<WAVEFORMATEX>();
            if description.is_null() {
                return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
            }
            description.write_unaligned(format());
            id.cast_mut().write(WAVE_FORMAT);
            Ok(description)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rate_becomes_the_one_of_the_recogniser() {
        for (rate, given, expected) in [
            (48_000, 4_800, 1_600),
            (8_000, 800, 1_600),
            (44_100, 4_410, 1_600),
        ] {
            let sound = Sound::default();
            let bytes = 1_000_i16.to_le_bytes().repeat(given / 2);
            // In two halves, whose seam must not show.
            assert!(sound.add(rate, &bytes) && sound.add(rate, &bytes));
            sound.finish();
            let samples = sound.take(usize::MAX);
            assert_eq!(samples.len(), expected, "{rate}");
            assert!(samples.iter().all(|sample| *sample == 1_000), "{rate}");
        }
    }

    #[test]
    fn a_recogniser_that_waits_is_let_go() {
        let sound = Arc::new(Sound::default());
        let waiting = sound.clone();
        let reader = std::thread::spawn(move || waiting.take(100).len());
        sound.add(RATE, &[1, 0, 2, 0]);
        sound.abandon();
        assert!(reader.join().unwrap() <= 2);
        assert!(sound.add(RATE, &[0; 200]), "late sound is no fault");
        assert!(sound.take(10).is_empty());
    }

    #[test]
    fn sound_cannot_pile_up_without_end() {
        let sound = Sound::default();
        let second = vec![0; RATE as usize * BYTES_PER_SAMPLE];
        let taken = (0..100).take_while(|_| sound.add(RATE, &second)).count();
        assert_eq!(taken, 31);
    }
}
