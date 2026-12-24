use super::*;

fn timing() -> Timing {
    Timing {
        anchor: -7,
        hold: 12.5,
        rate: -1.5,
        delay: 20.0,
        duration: 8_700.0,
        iterations: f64::INFINITY,
        iteration_start: 0.25,
        direction: Direction::AlternateReverse,
        fills_backwards: true,
        easing: Easing::Steps(4, true, false),
    }
}

fn motion() -> TransformMotion {
    let frame = |offset, easing, value| Frame {
        offset,
        easing,
        value,
    };
    TransformMotion {
        origin: [40.0, -3.0],
        parts: Arc::from([
            TransformPart {
                rest: Affine2D::translate(-50.0, 4.0),
                track: None,
            },
            TransformPart {
                rest: Affine2D::IDENTITY,
                track: Some(Track {
                    timing: timing(),
                    frames: vec![
                        frame(
                            0.0,
                            Easing::CubicBezier([0.1, -2.0, 0.3, 4.0]),
                            vec![Function::Translate([1.0, 2.0]), Function::Rotate(0.5)],
                        ),
                        frame(0.4, Easing::Linear, vec![]),
                        frame(
                            1.0,
                            Easing::Linear,
                            vec![Function::Scale([1.0, 2.0]), Function::Skew([0.1, 0.2])],
                        ),
                    ],
                }),
            },
        ]),
    }
}

fn round_trip(motion: &TransformMotion) -> Result<Option<Box<TransformMotion>>, ProtocolError> {
    let mut writer = WireWriter::new();
    encode(&mut writer, Some(motion))?;
    let bytes = writer.finish();
    let mut reader = WireReader::new(&bytes);
    let decoded = decode(&mut reader)?;
    reader.finish()?;
    Ok(decoded)
}

#[test]
fn effects_keep_their_exact_numbers() {
    assert_eq!(*round_trip(&motion()).unwrap().unwrap(), motion());
    let track = Track {
        timing: timing(),
        frames: [0.0, 1.0]
            .map(|value| Frame {
                offset: f64::from(value),
                easing: Easing::Linear,
                value,
            })
            .to_vec(),
    };
    let mut writer = WireWriter::new();
    encode_opacity(&mut writer, Some(&track)).unwrap();
    let bytes = writer.finish();
    let decoded = decode_opacity(&mut WireReader::new(&bytes)).unwrap();
    assert_eq!(decoded.as_deref(), Some(&track));
}

#[test]
fn malformed_effects_are_rejected() {
    let mut endless = motion();
    endless.origin[0] = f64::NAN;
    assert!(round_trip(&endless).is_err());
    let mut writer = WireWriter::new();
    encode(&mut writer, Some(&motion())).unwrap();
    let bytes = writer.finish();
    for length in 0..bytes.len() {
        assert!(decode(&mut WireReader::new(&bytes[..length])).is_err());
    }
    let mut parts = bytes;
    parts[0] = 5;
    assert!(decode(&mut WireReader::new(&parts)).is_err());
}
