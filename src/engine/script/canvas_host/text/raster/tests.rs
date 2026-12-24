use super::*;
use crate::engine::FontSpec;
use crate::engine::font::shaping::ShapeOptions;
use crate::engine::script::JsValue;

fn font(size: f32) -> FontSpec {
    FontSpec {
        family: "Arial".into(),
        size,
        weight: 400,
        italic: false,
        underline: false,
        letter_spacing: 0.0,
        word_spacing: 0.0,
        rtl: false,
        kerning: true,
        variants: Default::default(),
        features: Default::default(),
    }
}

fn run(text: &str, size: f32, stroke: Option<f32>, device: Option<[f64; 6]>) -> JsValue {
    CanvasTextFonts::new().run(
        text,
        &font(size),
        stroke,
        &ShapeOptions::default(),
        device.map(|values| Device::new(values).unwrap()),
    )
}

fn glyphs(run: &JsValue) -> &[JsValue] {
    let JsValue::Array(parts) = run else {
        panic!("refused run")
    };
    let JsValue::Array(glyphs) = &parts[3] else {
        panic!("run without glyphs")
    };
    glyphs
}

#[test]
fn a_scaled_glyph_is_the_glyph_of_the_scaled_size() {
    for stroke in [None, Some(1.0)] {
        let scaled = run("g", 11.0, stroke, Some([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
        let large = run("g", 22.0, stroke.map(|width| width * 2.0), None);
        assert_eq!(glyphs(&scaled).len(), 1);
        assert_eq!(glyphs(&scaled), glyphs(&large));
    }
}

#[test]
fn a_space_leaves_the_rest_of_the_line_on_the_device_path() {
    let scaled = run("a b", 11.0, None, Some([1.25, 0.0, 0.0, 1.25, 0.0, 0.0]));
    assert_eq!(glyphs(&scaled).len(), 2);
}

#[test]
fn places_snap_only_across_an_axis_aligned_baseline() {
    let place = |values| Device::new(values).unwrap().place(1.0, 0.0);
    let scale = 1.25;
    let upright = place([scale, 0.0, 0.0, scale, 0.0, 0.6]);
    assert_eq!(upright, ([1.0, 1.0], [1, 0]));
    let sideways = place([0.0, scale, -scale, 0.0, 0.6, 0.0]);
    assert_eq!(sideways, ([1.0, 1.0], [0, 1]));
    let slanted = place([1.0, 0.5, -0.5, 1.0, 0.5, 0.0]);
    assert_eq!(slanted, ([1.0, 0.0], [2, 2]));
}

#[test]
fn shapes_that_outlines_cannot_follow_are_refused() {
    let shape = |values, stroke| Device::new(values).unwrap().shape(10.0, stroke);
    let stretched = [2.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    assert!(shape(stretched, None).is_some());
    assert!(shape(stretched, Some(1.0)).is_none());
    assert!(shape([1.0, 1.0, -1.0, 1.0, 0.0, 0.0], Some(1.0)).is_some());
    assert!(shape([1000.0, 0.0, 0.0, 1000.0, 0.0, 0.0], None).is_none());
    assert!(Device::new([1.0, 0.0, 0.0, 0.0, 0.0, 0.0]).is_none());
    assert!(Device::new([f64::NAN, 0.0, 0.0, 1.0, 0.0, 0.0]).is_none());
}
