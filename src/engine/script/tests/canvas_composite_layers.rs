use super::*;

#[test]
fn native_whole_surface_compositing_matches_scalar_and_clipped_shadow_contracts() {
    let source = format!(
        "{}\ntestCanvasCompositeLayers((width,height)=>{{const c=document.createElement('canvas');c.width=width;c.height=height;return c;}});",
        include_str!("../../../../tests/canvas/composite-layers.js")
    );
    let (_, outcome) = execute_html(&format!("<script>{source}</script>"));
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}

/// `destination-out`, `source-atop` and `xor` keep the backdrop where the source is transparent, so
/// a shape alone must give what its whole layer gives.
#[test]
fn shapes_painted_alone_match_their_layer_for_operators_that_keep_the_backdrop() {
    let (_, outcome) = execute_html(
        r##"<script>
        const make = () => new OffscreenCanvas(90, 70).getContext('2d');
        const read = c => c.getImageData(0, 0, 90, 70).data;
        const backdrop = c => { c.fillStyle = 'rgba(40, 90, 200, .7)'; c.fillRect(0, 0, 60, 70);
            c.fillStyle = '#d82'; c.fillRect(20, 10, 30, 50); };
        const gradient = c => { const g = c.createRadialGradient(40, 30, 2, 40, 30, 28);
            g.addColorStop(0, 'rgba(255, 0, 0, .9)'); g.addColorStop(1, 'rgba(0, 0, 255, .2)'); return g; };
        const shapes = {
            circle: c => { c.beginPath(); c.arc(40, 30, 21, 0, 7); c.fill(); },
            line: c => { c.lineWidth = 7; c.beginPath(); c.moveTo(5, 9); c.lineTo(80, 55); c.stroke(); },
            rectangle: c => c.fillRect(11, 12, 55, 31),
            turned: c => { c.save(); c.translate(45, 35); c.rotate(.5); c.fillRect(-20, -9, 40, 18); c.restore(); },
            gradient: c => { c.fillStyle = gradient(c); c.beginPath(); c.arc(40, 30, 27, 0, 7); c.fill(); },
        };
        for (const operator of ['destination-out', 'source-atop', 'xor'])
            for (const [name, draw] of Object.entries(shapes)) for (const clipped of [false, true]) {
                const alone = make(), layered = make(), layer = make();
                backdrop(alone); backdrop(layered);
                for (const c of [alone, layer]) c.fillStyle = c.strokeStyle = 'rgba(30, 200, 90, .6)';
                draw(layer);
                for (const c of [alone, layered]) {
                    if (clipped) { c.beginPath(); c.rect(25, 5, 30, 40); c.clip(); }
                    c.globalCompositeOperation = operator;
                }
                draw(alone); layered.drawImage(layer.canvas, 0, 0);
                const actual = read(alone), expected = read(layered);
                const at = actual.findIndex((value, index) => {
                    // Straight colours carry little precision where hardly any alpha is left.
                    const alpha = expected[index | 3];
                    return Math.abs(value - expected[index]) * alpha > 2 * 255;
                });
                if (at >= 0) throw Error(`${operator} ${name} ${clipped}: byte ${at} is ${actual[at]}, not ${expected[at]}`);
            }
        </script>"##,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}

#[test]
fn plain_colours_read_in_script_are_those_of_the_css_parser() {
    let (_, outcome) = execute_html(
        r##"<script>
        const context = new OffscreenCanvas(1, 1).getContext('2d', {willReadFrequently: true});
        const pixel = color => { context.fillStyle = '#123456'; context.fillStyle = color;
            const kept = context.fillStyle; context.clearRect(0, 0, 1, 1); context.fillRect(0, 0, 1, 1);
            return [kept, ...context.getImageData(0, 0, 1, 1).data].join(); };
        // The space in front sends a colour to the parser.
        const check = color => { const a = pixel(color), b = pixel(' ' + color);
            if (a !== b) throw Error(`${color}: ${a}, not ${b}`); };
        for (let step = 0; step <= 1000; step++) check(`rgba(${step % 256},${step * 7 % 256},9,${step / 1000})`);
        for (let step = 0; step <= 510; step++) check(`rgba(200, 100, 50, ${step / 510})`);
        for (const color of ['rgb(1,2,3)', 'rgb(300, 999, 256)', 'rgba(1, 2, 3, .5)', 'rgba(1,2,3,7)',
            'rgba(1,2,3,0)', 'rgba(1,2,3,1.)', 'rgb(1,2,3,.25)', 'rgba(1,2,3)', 'rgba(1,2,3,)', 'rgb(1,2)',
            'rgba(1,2,3,.)', 'rgba(01, 002, 3, 00.50)', 'rgba(1,2,3,1e-1)', 'rgb( 1,2,3)', 'rgb(1  ,2,3)']) check(color);
        </script>"##,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}
