use super::*;
use crate::media_protocol::{MediaCodecFamily, MediaLimits};
use base64::Engine;

/// A 440 Hz tone with one AAC frame in each movie fragment.
fn tone() -> Vec<u8> {
    let encoded = include_str!("../../../../tests/fixtures/media/tone-frame-fragments.mp4.base64")
        .split_whitespace()
        .collect::<String>();
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .unwrap()
}

/// The initialization segment followed by one fragment, for every fragment.
fn single_frames(source: &[u8]) -> Vec<Vec<u8>> {
    let layout = FragmentLayout::of(source).unwrap();
    let starts = source
        .windows(4)
        .enumerate()
        .filter(|(_, kind)| kind == b"moof")
        .map(|(index, _)| index - 4)
        .chain([source.len()])
        .collect::<Vec<_>>();
    starts
        .windows(2)
        .map(|range| {
            [
                &source[..layout.initialization_end],
                &source[range[0]..range[1]],
            ]
            .concat()
        })
        .collect()
}

fn report(bytes: &[u8]) -> AudioTrackReport {
    crate::media_process::backend::decode_append(&[], bytes, MediaLimits::default())
        .unwrap()
        .audio
        .unwrap()
}

fn drain(queue: &mut AudioDecoderQueue) -> Vec<u8> {
    let mut output = Vec::new();
    while let Some(sample) = queue.next_sample().unwrap() {
        output.extend(sample);
    }
    output
}

fn whole() -> Vec<u8> {
    let source = tone();
    let output = drain(&mut AudioDecoderQueue::new(source.clone(), report(&source)).unwrap());
    assert!(output.iter().any(|byte| *byte != 0));
    output
}

fn largest_difference(left: &[u8], right: &[u8]) -> u16 {
    assert_eq!(left.len(), right.len());
    let samples = |bytes: &[u8]| {
        bytes
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>()
    };
    samples(left)
        .iter()
        .zip(samples(right))
        .map(|(left, right)| left.abs_diff(right))
        .max()
        .unwrap()
}

#[test]
fn single_frame_appends_sound_like_one_stream() {
    let frames = single_frames(&tone());
    assert!(frames.len() > 10);
    let mut queue = AudioDecoderQueue::new(frames[0].clone(), report(&frames[0])).unwrap();
    for frame in &frames[1..] {
        queue.append(frame.clone(), report(frame)).unwrap();
    }
    assert!(drain(&mut queue) == whole(), "the joined samples differ");
}

#[test]
fn an_append_after_the_queue_ran_dry_continues_the_sound() {
    let frames = single_frames(&tone());
    let mut queue = AudioDecoderQueue::new(frames[0].clone(), report(&frames[0])).unwrap();
    let mut output = drain(&mut queue);
    for frame in &frames[1..] {
        queue.append(frame.clone(), report(frame)).unwrap();
        output.extend(drain(&mut queue));
    }
    // A resumed decoder rounds differently, but it must not fade in like one without the frame before.
    let resumed = largest_difference(&output, &whole());
    assert!(resumed <= 32, "the resumed samples differ by {resumed}");
    let unprepared = frames
        .iter()
        .flat_map(|frame| drain(&mut AudioDecoderQueue::new(frame.clone(), report(frame)).unwrap()))
        .collect::<Vec<_>>();
    assert!(largest_difference(&unprepared, &whole()) > 1_000);
}

#[test]
fn separated_appends_do_not_share_a_decoder() {
    let frames = single_frames(&tone());
    let mut queue = AudioDecoderQueue::new(frames[0].clone(), report(&frames[0])).unwrap();
    queue.append(frames[5].clone(), report(&frames[5])).unwrap();
    assert!(!queue.segments[0].joins(&queue.segments[1]));
    assert_eq!(queue.codec, MediaCodecFamily::AacLc);
    assert!(!drain(&mut queue).is_empty());
}

#[test]
fn played_audio_is_released_and_the_rest_still_plays() {
    let frames = single_frames(&tone());
    let mut queue = AudioDecoderQueue::new(frames[0].clone(), report(&frames[0])).unwrap();
    assert_eq!(queue.release_before(u64::MAX), 0, "nothing was played");
    let mut output = drain(&mut queue);
    for frame in &frames[1..] {
        queue.append(frame.clone(), report(frame)).unwrap();
        output.extend(drain(&mut queue));
        assert!(queue.release_before(u64::MAX) > 0);
        assert_eq!(queue.segments.len(), 1);
    }
    assert!(largest_difference(&output, &whole()) <= 32);
}

#[test]
fn repeated_sound_replaces_the_queued_copy() {
    let frames = single_frames(&tone());
    let mut queue = AudioDecoderQueue::new(frames[0].clone(), report(&frames[0])).unwrap();
    // The later frames arrive first, and all of them twice.
    for frame in frames[1..].iter().rev() {
        assert_eq!(queue.append(frame.clone(), report(frame)).unwrap(), 0);
    }
    for frame in &frames[1..] {
        let replaced = queue.append(frame.clone(), report(frame)).unwrap();
        assert_eq!(replaced, frame.len() as u64);
    }
    // Frames that were already decoded do not play again.
    let mut output = queue.next_sample().unwrap().unwrap();
    queue.append(frames[0].clone(), report(&frames[0])).unwrap();
    output.extend(drain(&mut queue));
    assert!(largest_difference(&output, &whole()) <= 32);
}
