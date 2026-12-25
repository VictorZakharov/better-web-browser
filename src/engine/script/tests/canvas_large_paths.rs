use super::*;

/// Paints a ring of a hundred bushes, each a circle of over a hundred points, as one shape, the
/// way a map draws them. Every way gets a script of its own, for it is slow without optimization.
fn paint_ring(paint: &str) {
    let (_, outcome) = execute_html(&format!(
        r##"<script>
        const context = new OffscreenCanvas(600, 600).getContext('2d');
        const ring = () => {{
            context.beginPath();
            for (let index = 0; index < 100; index++) {{
                const turn = index / 100 * Math.PI * 2, radius = 45 + index % 7;
                const x = 300 + 240 * Math.cos(turn), y = 300 + 240 * Math.sin(turn);
                context.moveTo(x + radius, y);
                context.arc(x, y, radius, 0, Math.PI * 2);
            }}
        }};
        context.fillStyle = '#040';
        {paint}
        // On the ring, in its hole and outside.
        const places = [[540, 300], [300, 60], [60, 300], [300, 540], [300, 300], [5, 5], [420, 300]];
        const seen = places.map(([x, y]) => context.getImageData(x, y, 1, 1).data[3]).join();
        if (seen !== '255,255,255,255,0,0,0') throw Error(seen);
        </script>"##
    ));
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}

#[test]
fn a_shape_of_a_hundred_circles_is_filled() {
    paint_ring("ring(); context.fill();");
}

#[test]
fn a_shape_of_a_hundred_circles_is_stroked() {
    paint_ring("context.lineWidth = 60; ring(); context.stroke();");
}

#[test]
fn a_shape_of_a_hundred_circles_clips() {
    paint_ring("ring(); context.clip(); context.fillRect(0, 0, 600, 600);");
}

#[test]
fn a_shape_of_a_hundred_circles_casts_a_shadow() {
    paint_ring("context.shadowColor = '#000'; context.shadowBlur = 2; ring(); context.fill();");
}

#[test]
fn a_shape_of_a_hundred_circles_is_filled_with_a_gradient() {
    paint_ring(
        "context.fillStyle = context.createLinearGradient(0, 0, 600, 0);
        context.fillStyle.addColorStop(0, '#040'); context.fillStyle.addColorStop(1, '#080');
        ring(); context.fill();",
    );
}
