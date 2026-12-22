use super::*;

/// Runs in a page and in a worker: every way of looking at a canvas, or of
/// painting it differently, must see the paths drawn before it.
const ORDER: &str = r#"
const make = () => new OffscreenCanvas(64, 64).getContext('2d');
const at = (context, x, y) => [...context.getImageData(x, y, 1, 1).data].join();
const bar = (context, color, x) => {
    context.strokeStyle = color; context.lineWidth = 8; context.beginPath();
    context.moveTo(x, 0); context.lineTo(x, 64); context.stroke();
};
const results = [];
const first = make();
bar(first, '#ff0000', 32); bar(first, '#00ff00', 34);
results.push(at(first, 33, 9), at(first, 29, 9));
// Another painter and a second canvas in between.
const second = make();
bar(first, '#0000ff', 32); bar(second, '#ff0000', 32);
first.fillStyle = '#ffffff'; first.fillRect(32, 0, 1, 64);
bar(first, 'rgba(0, 0, 0, 0.2)', 10);
results.push(at(first, 32, 9), at(first, 30, 9), at(second, 32, 9), at(first, 10, 9));
// Drawing a canvas elsewhere reads it; clearing by size drops waiting paths.
bar(second, '#00ff00', 32); const copy = make(); copy.drawImage(second.canvas, 0, 0);
bar(second, '#0000ff', 32);
results.push(at(copy, 32, 9), at(second, 32, 9));
bar(second, '#ff0000', 32); second.canvas.width = 64;
results.push(at(second, 32, 9));
// The clip, colour and transform of a path are those of its own call.
const third = make();
third.save(); third.beginPath(); third.rect(0, 0, 64, 20); third.clip();
bar(third, '#ff0000', 32); third.restore();
third.save(); third.translate(20, 0); third.scale(2, 1); bar(third, '#00ff00', 16); third.restore();
results.push(at(third, 32, 9), at(third, 32, 40), at(third, 52, 40), at(third, 45, 40), at(third, 42, 40));
"#;

const EXPECTED: &str = "0,255,0,255;255,0,0,255;255,255,255,255;0,0,255,255;255,0,0,255;0,0,0,51;\
0,255,0,255;0,0,255,255;0,0,0,0;255,0,0,255;0,0,0,0;0,255,0,255;0,255,0,255;0,0,0,0";

#[test]
fn waiting_paths_are_painted_before_anything_in_a_page_sees_the_canvas() {
    let (_, outcome) = execute_html(&format!(
        "<script>{ORDER} if (results.join(';') !== '{EXPECTED}') throw Error(results.join(';'));</script>"
    ));
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}

#[test]
fn waiting_paths_are_painted_before_anything_in_a_worker_sees_the_canvas() {
    let (runtime, outcome) = WorkerRuntime::start(
        "https://example.test/batch-worker.js",
        &format!("{ORDER} postMessage(results.join(';'));"),
        "",
        ScriptKind::Classic,
        std::sync::Arc::new(|url, _| Err(format!("unexpected {url}"))),
    );
    assert!(runtime.is_some());
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.messages, [format!("\"{EXPECTED}\"")]);
}

#[test]
fn shaded_rectangles_match_the_same_path_filled() {
    let (_, outcome) = execute_html(
        r#"<script>
        const draw = paint => {
            const context = new OffscreenCanvas(80, 60).getContext('2d');
            const tile = new OffscreenCanvas(5, 7).getContext('2d');
            tile.fillStyle = '#f80'; tile.fillRect(0, 0, 3, 4);
            const gradient = context.createLinearGradient(0, 0, 80, 60);
            gradient.addColorStop(0, 'rgba(255, 0, 0, .8)'); gradient.addColorStop(1, 'blue');
            context.save(); context.beginPath(); context.arc(40, 30, 28, 0, 7); context.clip();
            context.fillStyle = gradient; paint(context, 2, 3, 61, 40);
            context.fillStyle = context.createPattern(tile.canvas, 'repeat'); paint(context, 9, 5, 50, 41);
            context.rotate(.2); context.fillStyle = gradient; paint(context, 11, 6, 44.5, 30.25);
            context.restore();
            return context.getImageData(0, 0, 80, 60).data;
        };
        const rectangle = draw((context, ...rect) => context.fillRect(...rect));
        const path = draw((context, ...rect) => {
            context.beginPath(); context.rect(...rect); context.fill();
        });
        if (!rectangle.some(value => value)) throw Error('nothing painted');
        const wrong = rectangle.findIndex((value, index) => value !== path[index]);
        if (wrong >= 0) throw Error(`${wrong}: ${rectangle[wrong]} ${path[wrong]}`);
        </script>"#,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}
