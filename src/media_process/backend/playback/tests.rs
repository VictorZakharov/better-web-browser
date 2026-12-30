use super::*;

#[test]
fn complete_video_only_fixture_seeks_with_media_foundation() {
    use base64::Engine as _;

    let encoded: String =
        include_str!("../../../../tests/fixtures/media/test-1s-video-fragmented.mp4.base64")
            .chars()
            .filter(|character| !character.is_ascii_whitespace())
            .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .expect("decode WPT H.264 fixture");
    let decoded =
        super::super::decode(&bytes, MediaLimits::default()).expect("decode video-only fixture");
    assert!(
        decoded.foundation.is_some(),
        "native handoff lost its platform"
    );
    let mut playback = decoded.playback.expect("video decoder");
    playback
        .seek(decoded.report.duration_100ns.saturating_sub(100_000))
        .expect("seek H.264-only MP4");
    assert!(
        playback
            .next_frame()
            .expect("decode sought frame")
            .is_some()
    );
}

#[test]
fn adaptive_decode_retains_native_platform_through_audio_and_first_video_frame() {
    use base64::Engine as _;
    let fixture = |encoded: &str| {
        base64::engine::general_purpose::STANDARD
            .decode(encoded.split_whitespace().collect::<String>())
            .unwrap()
    };
    let video = fixture(include_str!(
        "../../../../tests/fixtures/media/test-1s-video-fragmented.mp4.base64"
    ));
    let audio = fixture(include_str!(
        "../../../../tests/fixtures/media/test-1s-audio-fragmented.mp4.base64"
    ));
    let mut decoded = super::super::decode_tracks(&video, &audio, MediaLimits::default()).unwrap();
    assert!(
        decoded.foundation.is_some(),
        "AAC inspection dropped the last native platform reference"
    );
    let report = decoded.report;
    let mut pcm = super::super::AudioDecoder::open(
        &audio,
        report.audio_codec,
        report.audio_samples,
        report.audio_sample_rate,
        report.audio_channels,
    )
    .unwrap();
    assert!(pcm.next_sample().unwrap().is_some());
    assert!(
        decoded
            .playback
            .as_mut()
            .unwrap()
            .next_frame()
            .unwrap()
            .is_some()
    );
    // Retaining the guard also covers the lazy first H.264 transform activation.
    assert!(decoded.foundation.is_some());
}
use crate::media_process::backend::fragmented_mp4::VideoSample;

#[test]
fn queued_segments_retain_encoded_tracks_not_native_decoders() {
    // Metadata-only tracks deliberately have no decodable bitstream: enqueueing must not
    // activate a native transform. The parser validates real tracks before this boundary.
    let limits = MediaLimits::default();
    let mut playback = VideoDecoder::open_fragmented(track_at(0), limits).unwrap();
    for index in 1..128 {
        playback
            .append(VideoDecoder::open_fragmented(track_at(index * 333_333), limits).unwrap())
            .unwrap();
    }
    let Decoder::Transform(playback) = playback.inner else {
        panic!("fragmented backend")
    };
    assert_eq!(playback.segments.len(), 128);
    assert_eq!(playback.samples, 128);
    assert!(
        playback.active.is_none(),
        "queued segments opened native decoders"
    );
}

fn track_at(timestamp_100ns: i64) -> VideoTrack {
    VideoTrack {
        width: 16,
        height: 16,
        nal_length_size: 4,
        sequence_header: Vec::new(),
        samples: vec![VideoSample {
            bytes: vec![0, 0, 0, 1, 0],
            timestamp_100ns,
            duration_100ns: 333_333,
            key_frame: true,
        }],
        encoded_bytes: 100,
    }
}

#[test]
fn only_played_segments_are_released() {
    let limits = MediaLimits::default();
    let mut video = VideoDecoder::open_fragmented(track_at(0), limits).unwrap();
    for start in [10_000_000, 20_000_000, 30_000_000] {
        video
            .append(VideoDecoder::open_fragmented(track_at(start), limits).unwrap())
            .unwrap();
    }
    assert_eq!(video.release_before(40_000_000), 0, "nothing was played");
    let Decoder::Transform(playback) = &mut video.inner else {
        panic!("fragmented backend")
    };
    playback.current = 2;
    assert_eq!(video.release_before(15_000_000), 200);
    let Decoder::Transform(playback) = &video.inner else {
        panic!("fragmented backend")
    };
    assert_eq!((playback.current, playback.samples), (0, 2));
    assert!(playback.segments[0].contains(20_000_000));
    assert!(!playback.segments[0].contains(5));
}

/// One key frame each second.
fn seconds(range: std::ops::Range<i64>, width: u32) -> VideoTrack {
    let mut track = track_at(0);
    track.width = width;
    track.samples = range
        .map(|second| VideoSample {
            timestamp_100ns: second * 10_000_000,
            duration_100ns: 10_000_000,
            ..track.samples[0].clone()
        })
        .collect();
    track
}

/// The width and the seconds of every queued segment.
fn queued(video: &VideoDecoder) -> Vec<(u32, Vec<i64>)> {
    let Decoder::Transform(playback) = &video.inner else {
        panic!("fragmented backend")
    };
    playback
        .segments
        .iter()
        .map(|segment| {
            let seconds = segment
                .samples
                .iter()
                .map(|sample| sample.timestamp_100ns / 10_000_000);
            (segment.width, seconds.collect())
        })
        .collect()
}

#[test]
fn appended_video_replaces_what_is_queued_for_the_same_time() {
    let limits = MediaLimits::default();
    let append = |video: &mut VideoDecoder, track| {
        video
            .append(VideoDecoder::open_fragmented(track, limits).unwrap())
            .unwrap()
    };
    let mut video = VideoDecoder::open_fragmented(seconds(0..2, 720), limits).unwrap();
    append(&mut video, seconds(2..4, 720));
    append(&mut video, seconds(4..6, 720));
    assert_eq!(append(&mut video, seconds(2..4, 1080)), 100);
    assert_eq!(
        queued(&video),
        [(720, vec![0, 1]), (1080, vec![2, 3]), (720, vec![4, 5])]
    );
    // An append in the middle leaves both ends of the old one.
    assert_eq!(append(&mut video, seconds(5..6, 1080)), 0);
    assert_eq!(append(&mut video, seconds(1..3, 480)), 0);
    assert_eq!(
        queued(&video),
        [
            (720, vec![0]),
            (480, vec![1, 2]),
            (1080, vec![3]),
            (720, vec![4]),
            (1080, vec![5])
        ]
    );
}

#[test]
fn video_for_a_time_that_has_passed_is_kept_for_seeking() {
    let limits = MediaLimits::default();
    let mut video = VideoDecoder::open_fragmented(seconds(4..6, 720), limits).unwrap();
    let Decoder::Transform(playback) = &mut video.inner else {
        panic!("fragmented backend")
    };
    playback.current = 1;
    playback.position_100ns = Some(50_000_000);
    playback.place(seconds(0..2, 720));
    assert_eq!((playback.current, playback.segments.len()), (2, 2));
    playback.place(seconds(6..8, 720));
    assert_eq!((playback.current, playback.segments.len()), (2, 3));
    assert_eq!(playback.segments[2].start_100ns(), 60_000_000);
}

#[test]
fn a_piece_that_continues_a_group_of_pictures_is_decoded_with_its_key_frame() {
    use base64::Engine as _;
    let limits = MediaLimits::default();
    let encoded =
        include_str!("../../../../tests/fixtures/media/test-1s-video-fragmented.mp4.base64");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded.split_whitespace().collect::<String>())
        .unwrap();
    let track = super::super::fragmented_mp4::parse_video(&bytes, limits).unwrap();
    let frames = |video: &mut VideoDecoder| {
        std::iter::from_fn(|| video.next_frame().unwrap())
            .map(|frame| frame.timestamp_100ns)
            .collect::<Vec<_>>()
    };
    let whole = frames(&mut VideoDecoder::open_fragmented(track.clone(), limits).unwrap());
    let middle = (1..track.samples.len())
        .rev()
        .find(|index| !track.samples[*index].key_frame)
        .unwrap();
    let split = middle.min(track.samples.len() / 2);
    assert!(!track.samples[split].key_frame);
    let mut first = track.clone();
    let mut second = track;
    second.samples.drain(..split);
    first.samples.truncate(split);

    // Before the first piece was decoded, while it is, and after its last frame was shown.
    for decoded in [0, 3, usize::MAX] {
        let mut video = VideoDecoder::open_fragmented(first.clone(), limits).unwrap();
        let mut shown = Vec::new();
        while shown.len() < decoded
            && let Some(frame) = video.next_frame().unwrap()
        {
            shown.push(frame.timestamp_100ns);
        }
        let next = VideoDecoder::open_fragmented(second.clone(), limits).unwrap();
        video.append(next).unwrap();
        shown.extend(frames(&mut video));
        shown.dedup();
        assert_eq!(shown, whole, "after {decoded} frames");
    }
}

/// Players append a segment every few seconds. Opening a decoder for each one took longer than a
/// frame lasts, so frames were dropped at every start of a segment.
#[test]
fn one_decoder_plays_the_segments_that_follow_each_other() {
    use base64::Engine as _;
    let limits = MediaLimits::default();
    let encoded =
        include_str!("../../../../tests/fixtures/media/test-1s-video-fragmented.mp4.base64");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded.split_whitespace().collect::<String>())
        .unwrap();
    let first = super::super::fragmented_mp4::parse_video(&bytes, limits).unwrap();
    let length = first.duration_100ns() as i64;
    let mut second = first.clone();
    for sample in &mut second.samples {
        sample.timestamp_100ns += length;
    }
    let mut expected = [&first, &second]
        .iter()
        .flat_map(|track| track.samples.iter().map(|sample| sample.timestamp_100ns))
        .collect::<Vec<_>>();
    expected.sort_unstable();

    for replaced in [false, true] {
        let mut video = VideoDecoder::open_fragmented(first.clone(), limits).unwrap();
        let add = |video: &mut VideoDecoder| {
            let next = VideoDecoder::open_fragmented(second.clone(), limits).unwrap();
            video.append(next).unwrap();
        };
        add(&mut video);
        let mut shown = Vec::new();
        let mut entered_with_same_decoder = false;
        while let Some(frame) = video.next_frame().unwrap() {
            shown.push(frame.timestamp_100ns);
            let given = |video: &VideoDecoder| {
                let Decoder::Transform(playback) = &video.inner else {
                    panic!("fragmented backend")
                };
                (playback.current, playback.joined)
            };
            entered_with_same_decoder |=
                given(&video) == (1, 0) && frame.timestamp_100ns as u64 == second.start_100ns();
            if replaced && shown.len() + 2 == first.samples.len() {
                assert_eq!(given(&video), (0, 1), "the second segment was not joined");
                add(&mut video);
                assert_eq!(
                    given(&video),
                    (0, 0),
                    "the replaced frames are still decoded"
                );
            }
        }
        assert!(entered_with_same_decoder);
        shown.dedup();
        assert_eq!(shown, expected, "replaced: {replaced}");
    }
}
