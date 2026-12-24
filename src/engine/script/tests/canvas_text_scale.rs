//! Canvas text is drawn in canvas pixels, not stretched from pictures at the font's size.
use super::*;

fn assert_text(script: &str) {
    let (dom, outcome) = execute_html(&format!(
        r#"<body><output id="status">waiting</output><script>
        const draw = (font, paint, use) => {{
            const canvas = document.createElement('canvas');
            canvas.width = 160; canvas.height = 80;
            const context = canvas.getContext('2d');
            context.font = font;
            paint(context);
            use(context);
            return context.getImageData(0, 0, 160, 80).data;
        }};
        const plain = context => {{ context.fillStyle = '#204060'; }};
        const same = (left, right) => left.every((value, index) => value === right[index]);
        const inked = data => data.some((value, index) => index % 4 === 3 && value);
        {script}
        document.getElementById('status').textContent = checks.every(Boolean) ? 'yes' : checks.join(',');
        </script></body>"#
    ));
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(
        dom.elements_named("output").next().unwrap().text_content(),
        "yes"
    );
}

#[test]
fn scaled_text_has_the_pixels_of_the_larger_font() {
    assert_text(
        r#"
        const gradient = context => {
            const fill = context.createLinearGradient(0, 0, 0, 80);
            fill.addColorStop(0, '#204060'); fill.addColorStop(1, '#204060');
            context.fillStyle = context.strokeStyle = fill;
        };
        const shadow = context => {
            plain(context);
            context.shadowColor = '#ff0000'; context.shadowBlur = 4; context.shadowOffsetX = 3;
        };
        const checks = [];
        for (const paint of [plain, gradient, shadow]) {
            const large = draw('40px Arial', paint, context => context.fillText('g', 20, 50));
            const scaled = draw('20px Arial', paint, context => {
                context.scale(2, 2); context.fillText('g', 10, 25);
            });
            checks.push(inked(large), same(large, scaled));
        }
        const stroke = (font, use) => draw(font, plain, use);
        checks.push(same(
            stroke('40px Arial', context => { context.lineWidth = 4; context.strokeText('g', 20, 50); }),
            stroke('20px Arial', context => { context.lineWidth = 2; context.scale(2, 2); context.strokeText('g', 10, 25); })));
    "#,
    );
}

#[test]
fn turned_and_narrowed_text_shows_no_stretched_pixels() {
    assert_text(
        r#"
        // A picture stretched four times is made of 4 by 4 blocks of one value.
        const blocks = data => {
            let mixed = 0;
            for (let y = 0; y < 80; y += 4) for (let x = 0; x < 160; x += 4) {
                const first = data[(y * 160 + x) * 4 + 3];
                let differs = false;
                for (let row = 0; row < 4; row++) for (let column = 0; column < 4; column++)
                    differs ||= data[((y + row) * 160 + x + column) * 4 + 3] !== first;
                mixed += differs;
            }
            return mixed;
        };
        const large = draw('10px Arial', plain, context => { context.scale(4, 4); context.fillText('Sg', 4, 14); });
        const turned = draw('10px Arial', plain, context => {
            context.translate(160, 80); context.rotate(Math.PI); context.scale(4, 4); context.fillText('Sg', 4, 14);
        });
        const mirrored = draw('10px Arial', plain, context => {
            context.translate(160, 0); context.scale(-4, 4); context.fillText('Sg', 4, 14);
        });
        const narrowed = draw('40px Arial', plain, context => context.fillText('WWWW', 8, 50, 40));
        let right = 0;
        for (let index = 3; index < narrowed.length; index += 4)
            if (narrowed[index]) right = Math.max(right, (index >> 2) % 160);
        const checks = [blocks(large) > 20, blocks(turned) > 20, blocks(mirrored) > 20,
            inked(narrowed), right <= 49];
    "#,
    );
}

#[test]
fn moving_unscaled_text_by_whole_pixels_keeps_its_pixels() {
    assert_text(
        r#"
        const placed = draw('13px Arial', plain, context => context.fillText('Draws 359', 9, 30));
        const moved = draw('13px Arial', plain, context => { context.translate(4, 10); context.fillText('Draws 359', 5, 20); });
        const checks = [inked(placed), same(placed, moved)];
    "#,
    );
}
