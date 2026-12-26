use super::*;

const WIDTH: u32 = 320;
const HEIGHT: u32 = 180;

/// A gray picture with a brighter square that moves.
fn picture(number: usize) -> Vec<u8> {
    let (width, height) = (WIDTH as usize, HEIGHT as usize);
    let mut nv12 = vec![60; width * height];
    for row in 40..80 {
        nv12[row * width + number * 8..][..40].fill(200);
    }
    nv12.resize(width * height * 3 / 2, 128);
    nv12
}

fn encode(live: &mut LiveVideo, number: usize, key_frame: bool) -> (bool, Vec<u8>) {
    let nv12 = picture(number);
    let request = LiveVideoPicture {
        request_id: number as u64 + 1,
        stream_id: 1,
        timestamp_100ns: number as u64 * 333_333,
        length: nv12.len() as u64,
        work: LiveVideoWork::Encode {
            width: WIDTH,
            height: HEIGHT,
            bits_per_second: 600_000,
            key_frame,
        },
    };
    match live.process(request.validate().unwrap(), &nv12).unwrap() {
        LiveVideoResult::Encoded { key_frame, bytes } => (key_frame, bytes),
        _ => panic!("the encoder held picture {number} back"),
    }
}

fn decode(live: &mut LiveVideo, number: usize, unit: &[u8]) -> Option<Picture> {
    let request = LiveVideoPicture {
        request_id: 100 + number as u64,
        stream_id: 2,
        timestamp_100ns: number as u64 * 333_333,
        length: unit.len() as u64,
        work: LiveVideoWork::Decode,
    };
    match live.process(request, unit).unwrap() {
        LiveVideoResult::Decoded(picture) => Some(picture),
        _ => None,
    }
}

#[test]
fn pictures_survive_encoding_and_decoding_without_delay() {
    let mut live = LiveVideo::default();
    for number in 0..12 {
        let (key, unit) = encode(&mut live, number, number == 0 || number == 6);
        assert_eq!(key, number == 0 || number == 6, "picture {number}");
        assert!(unit.starts_with(&[0, 0, 0, 1]) || unit.starts_with(&[0, 0, 1]));
        let shown = decode(&mut live, number, &unit).expect("a picture for each unit");
        assert_eq!((shown.width, shown.height), (WIDTH, HEIGHT));
        assert_eq!(shown.nv12.len(), picture(0).len());
        let at = |x: usize, y: usize| shown.nv12[y * WIDTH as usize + x];
        assert!(at(number * 8 + 20, 60) > 180, "picture {number}");
        assert!(at(300, 150) < 80, "picture {number}");
    }
}

#[test]
fn a_broken_unit_ends_only_its_own_stream() {
    let mut live = LiveVideo::default();
    let (_, unit) = encode(&mut live, 0, true);
    let _ = decode(&mut live, 0, &[0, 0, 0, 1, 0x65, 0xff, 0xff]);
    live.close(2);
    assert!(decode(&mut live, 1, &unit).is_some());
    encode(&mut live, 1, false);
}
