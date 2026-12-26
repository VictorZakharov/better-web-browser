//! Opus and G.711, in packets of 20 ms.

const MAX_PACKET_BYTES: usize = 1_275;
/// What one packet of captured sound holds at most.
const MAX_FRAMES: usize = 960;
/// Opus packets last up to 120 ms.
const MAX_DECODED_FRAMES: usize = 5_760;
/// Sound that is this far from its place starts a new stretch.
const TOLERANCE_100NS: u64 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Law {
    Mu,
    A,
}

enum Encoding {
    Opus(Option<(u32, opus::Encoder)>),
    Law(Law),
}

pub(super) struct AudioEncoder {
    encoding: Encoding,
    bits_per_second: Option<u32>,
    rate: u32,
    /// Interleaved, at `rate`.
    waiting: Vec<i16>,
    channels: u32,
    /// Where the next output sample lies in the coming input, in input samples.
    position: f64,
    /// The input sample before the coming ones.
    last: [i16; 2],
    /// The time of the first waiting sample.
    ticks: u64,
    expected_100ns: Option<u64>,
}

impl AudioEncoder {
    pub(super) fn new(codec: &str, bits_per_second: Option<u32>) -> Option<Self> {
        let (encoding, rate) = match codec.to_ascii_lowercase().as_str() {
            "opus" => (Encoding::Opus(None), 48_000),
            "pcmu" => (Encoding::Law(Law::Mu), 8_000),
            "pcma" => (Encoding::Law(Law::A), 8_000),
            _ => return None,
        };
        Some(Self {
            encoding,
            bits_per_second,
            rate,
            waiting: Vec::new(),
            channels: 1,
            position: 0.0,
            last: [0; 2],
            ticks: 0,
            expected_100ns: None,
        })
    }

    /// Each packet with the time of its first sample.
    pub(super) fn encode(
        &mut self,
        time_100ns: u64,
        rate: u32,
        channels: u32,
        bytes: &[u8],
    ) -> Vec<(u64, Vec<u8>)> {
        if rate == 0 || !(1..=2).contains(&channels) {
            return Vec::new();
        }
        let samples: Vec<i16> = bytes
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let frames = samples.len() / channels as usize;
        // G.711 has one channel.
        let kept = if matches!(self.encoding, Encoding::Law(_)) {
            1
        } else {
            channels
        };
        let expected = self.expected_100ns.unwrap_or(u64::MAX);
        if expected.abs_diff(time_100ns) > TOLERANCE_100NS || kept != self.channels {
            self.waiting.clear();
            self.channels = kept;
            self.position = 0.0;
            self.last = [0; 2];
            self.ticks = super::ticks(time_100ns, self.rate.into());
        }
        self.expected_100ns = Some(time_100ns + frames as u64 * 10_000_000 / u64::from(rate));
        self.resample(&samples, rate, channels as usize, kept as usize);

        let packet = self.rate as usize / 50 * kept as usize;
        let mut packets = Vec::new();
        let mut taken = 0;
        while self.waiting.len() - taken >= packet {
            let samples = &self.waiting[taken..taken + packet];
            if let Some(data) = compress(&mut self.encoding, self.bits_per_second, kept, samples) {
                packets.push((self.ticks, data));
            }
            self.ticks += u64::from(self.rate) / 50;
            taken += packet;
        }
        self.waiting.drain(..taken);
        packets
    }

    fn resample(&mut self, samples: &[i16], rate: u32, channels: usize, kept: usize) {
        if rate == self.rate && channels == kept {
            self.waiting.extend_from_slice(samples);
            return;
        }
        let frames = samples.len() / channels;
        let value = |frame: usize, channel: usize| -> f64 {
            if kept == channels {
                samples[frame * channels + channel].into()
            } else {
                let all = &samples[frame * channels..][..channels];
                all.iter().map(|sample| f64::from(*sample)).sum::<f64>() / channels as f64
            }
        };
        let step = f64::from(rate) / f64::from(self.rate);
        while self.position + step.max(1.0) <= frames as f64 {
            for channel in 0..kept {
                let before = |frame: usize| match frame.checked_sub(1) {
                    Some(frame) => value(frame, channel),
                    None => self.last[channel].into(),
                };
                let start = self.position as usize;
                let sample = if step > 1.0 {
                    // The mean of what a longer sample covers keeps high sounds from folding.
                    let end = ((self.position + step) as usize).clamp(start + 1, frames);
                    (start..end).map(|frame| value(frame, channel)).sum::<f64>()
                        / (end - start) as f64
                } else {
                    let part = self.position.fract();
                    before(start) * (1.0 - part) + before(start + 1) * part
                };
                self.waiting.push(sample.round() as i16);
            }
            self.position += step;
        }
        self.position -= frames as f64;
        if let Some(last) = frames.checked_sub(1) {
            for channel in 0..kept {
                self.last[channel] = value(last, channel) as i16;
            }
            self.position = self.position.max(0.0);
        }
    }
}

fn compress(
    encoding: &mut Encoding,
    bits_per_second: Option<u32>,
    channels: u32,
    samples: &[i16],
) -> Option<Vec<u8>> {
    match encoding {
        Encoding::Law(law) => Some(samples.iter().map(|sample| law.encode(*sample)).collect()),
        Encoding::Opus(slot) => {
            if slot.as_ref().is_none_or(|(own, _)| *own != channels) {
                let layout = match channels {
                    1 => opus::Channels::Mono,
                    _ => opus::Channels::Stereo,
                };
                let mut encoder =
                    opus::Encoder::new(48_000, layout, opus::Application::Voip).ok()?;
                let bits =
                    bits_per_second.map_or(32_000 * channels, |bits| bits.clamp(6_000, 510_000));
                encoder.set_bitrate(opus::Bitrate::Bits(bits as i32)).ok()?;
                // A packet repeats the one before roughly, for when that got lost.
                encoder.set_inband_fec(true).ok()?;
                encoder.set_packet_loss_perc(5).ok()?;
                *slot = Some((channels, encoder));
            }
            let (_, encoder) = slot.as_mut()?;
            encoder.encode_vec(samples, MAX_PACKET_BYTES).ok()
        }
    }
}

pub(super) struct DecodedAudio {
    /// Since the first packet, in the clock of the codec.
    pub ticks: u64,
    pub frames: u32,
    pub bytes: Vec<u8>,
}

enum Decoding {
    Opus(opus::Decoder),
    Law(Law),
}

pub(super) struct AudioDecoder {
    codec: String,
    decoding: Decoding,
    next: Option<u64>,
}

impl AudioDecoder {
    pub(super) fn new(codec: &str) -> Option<Self> {
        let decoding = match codec.to_ascii_lowercase().as_str() {
            "opus" => Decoding::Opus(opus::Decoder::new(48_000, opus::Channels::Stereo).ok()?),
            "pcmu" => Decoding::Law(Law::Mu),
            "pcma" => Decoding::Law(Law::A),
            _ => return None,
        };
        Some(Self {
            codec: codec.to_owned(),
            decoding,
            next: None,
        })
    }

    pub(super) fn codec(&self) -> &str {
        &self.codec
    }

    pub(super) fn rate(&self) -> u32 {
        match self.decoding {
            Decoding::Opus(_) => 48_000,
            Decoding::Law(_) => 8_000,
        }
    }

    pub(super) fn channels(&self) -> u32 {
        match self.decoding {
            Decoding::Opus(_) => 2,
            Decoding::Law(_) => 1,
        }
    }

    /// Packets come in order. One that is broken is lost like one that never came.
    pub(super) fn decode(&mut self, ticks: u64, data: &[u8]) -> Vec<DecodedAudio> {
        let mut decoded = Vec::new();
        match &mut self.decoding {
            Decoding::Law(law) => {
                let samples: Vec<i16> = data.iter().map(|byte| law.decode(*byte)).collect();
                self.next = Some(ticks + samples.len() as u64);
                split(ticks, &samples, 1, &mut decoded);
            }
            Decoding::Opus(decoder) => {
                let mut samples = vec![0; MAX_DECODED_FRAMES * 2];
                let missing = self.next.map_or(0, |next| ticks.saturating_sub(next)) as usize;
                // Opus makes up for what is missing in steps of 2.5 ms, if it is not too long.
                if (120..=MAX_DECODED_FRAMES).contains(&missing)
                    && missing.is_multiple_of(120)
                    && let Ok(frames) = decoder.decode(&[], &mut samples[..missing * 2], false)
                {
                    let start = ticks - missing as u64;
                    split(start, &samples[..frames * 2], 2, &mut decoded);
                }
                if let Ok(frames) = decoder.decode(data, &mut samples, false) {
                    self.next = Some(ticks + frames as u64);
                    split(ticks, &samples[..frames * 2], 2, &mut decoded);
                }
            }
        }
        decoded
    }
}

fn split(mut ticks: u64, samples: &[i16], channels: usize, decoded: &mut Vec<DecodedAudio>) {
    for part in samples.chunks(MAX_FRAMES * channels) {
        let frames = (part.len() / channels) as u32;
        decoded.push(DecodedAudio {
            ticks,
            frames,
            bytes: part
                .iter()
                .flat_map(|sample| sample.to_le_bytes())
                .collect(),
        });
        ticks += u64::from(frames);
    }
}

/// https://www.itu.int/rec/T-REC-G.711
impl Law {
    fn encode(self, sample: i16) -> u8 {
        let negative = sample < 0;
        match self {
            Self::Mu => {
                const BIAS: i32 = 0x84;
                let size = i32::from(sample).abs().min(32_635) + BIAS;
                let exponent = 24 - size.leading_zeros() as i32;
                let mantissa = size >> (exponent + 3) & 0x0f;
                !(u8::from(negative) << 7 | (exponent << 4 | mantissa) as u8)
            }
            Self::A => {
                let size = if negative {
                    !i32::from(sample)
                } else {
                    i32::from(sample)
                } >> 3;
                let value = if size < 32 {
                    size >> 1
                } else {
                    let exponent = 27 - size.leading_zeros() as i32;
                    exponent << 4 | size >> exponent & 0x0f
                };
                (value as u8 | u8::from(!negative) << 7) ^ 0x55
            }
        }
    }

    fn decode(self, byte: u8) -> i16 {
        let (value, negative) = match self {
            Self::Mu => (!byte, !byte & 0x80 != 0),
            Self::A => (byte ^ 0x55, (byte ^ 0x55) & 0x80 == 0),
        };
        let exponent = i32::from(value >> 4 & 7);
        let mantissa = i32::from(value & 0x0f);
        let size = match self {
            Self::Mu => ((mantissa << 3 | 0x84) << exponent) - 0x84,
            Self::A if exponent == 0 => mantissa << 4 | 8,
            Self::A => (mantissa << 4 | 0x108) << (exponent - 1),
        };
        (if negative { -size } else { size }) as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, channels: usize, start: usize, frames: usize) -> Vec<u8> {
        (start..start + frames)
            .flat_map(|frame| {
                let turn = frame as f64 / f64::from(rate) * 440.0 * std::f64::consts::TAU;
                let sample = (turn.sin() * 12_000.0) as i16;
                std::iter::repeat_n(sample, channels)
            })
            .flat_map(i16::to_le_bytes)
            .collect()
    }

    /// The pitch of what comes out, from the times it crosses zero.
    fn pitch(decoded: &[DecodedAudio], decoder: &AudioDecoder) -> f64 {
        let channels = decoder.channels() as usize;
        let samples: Vec<i16> = decoded
            .iter()
            .flat_map(|part| part.bytes.chunks_exact(2 * channels))
            .map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]]))
            .collect();
        let samples = &samples[samples.len() / 2..];
        let crossings = samples
            .windows(2)
            .filter(|pair| pair[0] < 0 && pair[1] >= 0)
            .count();
        assert!(samples.iter().any(|sample| *sample > 8_000), "too quiet");
        crossings as f64 / samples.len() as f64 * f64::from(decoder.rate())
    }

    #[test]
    fn a_tone_keeps_its_pitch_through_every_codec_and_rate() {
        for codec in ["opus", "PCMU", "PCMA"] {
            for (rate, channels) in [(48_000, 1), (48_000, 2), (44_100, 2), (16_000, 1)] {
                let mut encoder = AudioEncoder::new(codec, None).unwrap();
                let mut decoder = AudioDecoder::new(codec).unwrap();
                let mut decoded = Vec::new();
                let frames = rate as usize / 100;
                let mut first = None;
                let mut next = None;
                for number in 0..100 {
                    let bytes = tone(rate, channels, number * frames, frames);
                    let time = 5_000_000 + number as u64 * 100_000;
                    for (ticks, data) in encoder.encode(time, rate, channels as u32, &bytes) {
                        assert!(next.is_none_or(|next| next == ticks));
                        next = Some(ticks + u64::from(encoder.rate) / 50);
                        let start = *first.get_or_insert(ticks);
                        decoded.extend(decoder.decode(ticks - start, &data));
                    }
                }
                let heard = pitch(&decoded, &decoder);
                assert!(
                    (heard - 440.0).abs() < 8.0,
                    "{codec} {rate} {channels}: {heard}"
                );
            }
        }
    }

    #[test]
    fn lost_sound_is_made_up_for_and_long_gaps_are_not() {
        let mut encoder = AudioEncoder::new("opus", None).unwrap();
        let mut packets = Vec::new();
        for number in 0..20 {
            let bytes = tone(48_000, 1, number * 960, 960);
            packets.extend(encoder.encode(number as u64 * 200_000, 48_000, 1, &bytes));
        }
        let mut decoder = AudioDecoder::new("opus").unwrap();
        let mut played = |number: usize| -> Vec<u64> {
            let (ticks, data) = &packets[number];
            let parts = decoder.decode(*ticks, data);
            parts.iter().map(|part| part.ticks / 960).collect()
        };
        assert_eq!(played(0), [0]);
        assert_eq!(played(3), [1, 2, 3]);
        assert_eq!(played(15), [15]);
    }

    #[test]
    fn companded_values_come_back_close() {
        for law in [Law::Mu, Law::A] {
            for sample in (-32_000..32_000).step_by(37) {
                let heard = i32::from(law.decode(law.encode(sample as i16)));
                assert!(
                    (heard - sample).abs() <= sample.abs() / 16 + 16,
                    "{sample}: {heard}"
                );
            }
        }
        assert_eq!(Law::Mu.encode(0), 0xff);
        assert_eq!(Law::A.encode(0), 0xd5);
    }
}
