use super::*;

const WIDTH: usize = 64;
const HEIGHT: usize = 48;

fn geometry(points: &[[f64; 2]], closed: bool) -> Vec<f64> {
    let mut geometry = vec![points.len() as f64, f64::from(u8::from(closed))];
    geometry.extend(points.iter().flatten());
    geometry
}

fn numbers(region: [f64; 4], kind: f64, geometry: &[f64], clip: f64) -> [f64; NUMBERS] {
    let mut numbers = [0.0; NUMBERS];
    numbers[..4].copy_from_slice(&region);
    numbers[4..8].copy_from_slice(&[200.0, 40.0, 90.0, 180.0]);
    numbers[8] = 0.75;
    numbers[9] = clip;
    numbers[10] = geometry.len() as f64;
    numbers[11] = kind;
    if kind == 2.0 {
        numbers[12] = 3.5;
        numbers[13] = 10.0;
        numbers[14] = 1.0;
        numbers[15] = 2.0;
        numbers[16..22].copy_from_slice(&[1.0, 0.25, 0.0, 1.0, 2.0, 1.0]);
    }
    numbers
}

fn backdrop() -> Vec<u8> {
    (0..WIDTH * HEIGHT * 4)
        .map(|index| (index * 37 + index / 13) as u8)
        .collect()
}

/// The general painter on a copied region, written back row by row.
fn general(
    bitmap: &mut [u8],
    values: &[f64; NUMBERS],
    points: &[[f64; 2]],
    closed: bool,
    clip: Option<&[u8]>,
) {
    let [left, top, width, height] = [values[0], values[1], values[2], values[3]];
    let parts = serde_json::json!([{ "points": points, "closed": closed }]);
    let request = if values[11] == 2.0 {
        serde_json::json!({
            "width": width as u32, "height": height as u32, "left": left as i32, "top": top as i32,
            "line_width": values[12], "miter_limit": values[13], "cap": "round", "join": "bevel",
            "transform": values[16..22], "dash": [], "dash_offset": 0, "antialias": true, "parts": parts
        })
    } else {
        serde_json::json!({
            "width": width as u32, "height": height as u32, "left": left as i32, "top": top as i32,
            "rule": if values[11] == 1.0 { "evenodd" } else { "nonzero" }, "parts": parts
        })
    };
    let rows = |row: usize| ((row + top as usize) * WIDTH + left as usize) * 4;
    let stride = width as usize * 4;
    let region = (0..height as usize)
        .flat_map(|row| bitmap[rows(row)..rows(row) + stride].to_vec())
        .collect();
    let number = |value: f64| JsValue::from(value);
    let painted = super::super::solid_path::paint(&[
        JsValue::from("canvasPaintSolidPath".to_owned()),
        JsValue::from(if values[11] == 2.0 { "stroke" } else { "fill" }.to_owned()),
        JsValue::from(request.to_string()),
        JsValue::Bytes(region),
        JsValue::Array(values[4..8].iter().map(|value| number(*value)).collect()),
        number(values[8]),
        clip.map_or(JsValue::Null, |bits| JsValue::Bytes(bits.to_vec())),
        number(WIDTH as f64),
        number(HEIGHT as f64),
        number(left),
        number(top),
    ]);
    let painted = painted.as_bytes().expect("general painter").to_vec();
    for (row, pixels) in painted.chunks_exact(stride).enumerate() {
        bitmap[rows(row)..rows(row) + stride].copy_from_slice(pixels);
    }
}

const STAR: [[f64; 2]; 5] = [
    [8.0, 6.0],
    [40.0, 30.5],
    [6.5, 28.0],
    [38.0, 7.0],
    [22.0, 37.0],
];

fn clip_bits() -> Vec<u8> {
    (0..(WIDTH * HEIGHT).div_ceil(8))
        .map(|index| (index * 91) as u8)
        .collect()
}

/// Overlapping translucent paths: any change of order changes the pixels.
fn batch(count: usize) -> (Vec<f64>, Vec<f64>, Vec<u8>) {
    let clip = clip_bits();
    let mut all = Vec::new();
    let mut shapes = Vec::new();
    let mut expected = backdrop();
    for index in 0..count {
        let shift = (index % 9) as f64 * 0.75;
        let points = STAR.map(|[x, y]| [x + shift, y - shift / 2.0]);
        let closed = index % 2 == 0;
        let geometry = geometry(&points, closed);
        // The second region is small and cuts the shape on every side.
        let region = [[3.0, 2.0, 50.0, 44.0], [20.0, 12.0, 12.0, 11.0]][index % 2];
        let clipped = index % 5 == 0;
        let mut values = numbers(region, (index % 3) as f64, &geometry, f64::from(clipped));
        values[4] = (index * 40 % 256) as f64;
        general(
            &mut expected,
            &values,
            &points,
            closed,
            clipped.then_some(clip.as_slice()),
        );
        all.extend(values);
        shapes.extend(geometry);
    }
    (all, shapes, expected)
}

#[test]
fn a_batch_matches_painting_each_path_in_turn() {
    // One path, a batch that uses the cache, and one spread over threads.
    for count in [1, 3, MAX_CACHED_BATCH, 200] {
        let (numbers, geometry, expected) = batch(count);
        assert_ne!(expected, backdrop());
        for _ in 0..2 {
            let mut actual = backdrop();
            paint(
                &mut actual,
                &numbers,
                &geometry,
                &[&clip_bits()],
                [WIDTH, HEIGHT],
            )
            .expect("valid batch");
            assert!(actual == expected, "{count} paths");
        }
    }
}

#[test]
fn malformed_batches_leave_the_bitmap_unchanged() {
    let shape = geometry(&STAR, false);
    let valid = numbers([3.0, 2.0, 50.0, 44.0], 2.0, &shape, 1.0);
    let clip = clip_bits();
    let refuse = |change: &dyn Fn(&mut [f64; NUMBERS]), clips: &[&[u8]], size: [usize; 2]| {
        let mut second = valid;
        change(&mut second);
        let mut bitmap = backdrop();
        let numbers = [valid, second].concat();
        let geometry = [shape.clone(), shape.clone()].concat();
        assert!(paint(&mut bitmap, &numbers, &geometry, clips, size).is_none());
        assert!(bitmap == backdrop());
    };
    let size = [WIDTH, HEIGHT];
    let clips = [clip.as_slice()];
    refuse(&|_| (), &clips, [WIDTH - 1, HEIGHT]);
    refuse(&|_| (), &[], size);
    refuse(&|_| (), &[&clip[1..]], size);
    refuse(&|values| values[0] = 20.0, &clips, size);
    refuse(&|values| values[1] = -1.0, &clips, size);
    refuse(&|values| values[2] = 0.0, &clips, size);
    refuse(&|values| values[3] = 43.5, &clips, size);
    refuse(&|values| values[4] = f64::NAN, &clips, size);
    refuse(&|values| values[8] = 1.5, &clips, size);
    refuse(&|values| values[9] = 2.0, &clips, size);
    refuse(&|values| values[10] = 4096.0, &clips, size);
    refuse(&|values| values[11] = 5.0, &clips, size);
    refuse(&|values| values[14] = 9.0, &clips, size);
}
