use super::*;

/// Draws the same shapes twice. Looking at one canvas after every call paints each shape at once;
/// the other keeps everything waiting until the end.
#[test]
fn waiting_paints_of_every_kind_give_the_pixels_of_painting_at_once() {
    let (_, outcome) = execute_html(
        r##"<script>
        const steps = [
            c => { c.fillStyle = '#336699'; c.fillRect(0, 0, 96, 80); },
            c => { c.fillStyle = 'rgba(255, 200, 0, .4)'; c.fillRect(8, 6, 50, 40); },
            c => { c.fillStyle = 'rgba(0, 255, 0, .7)'; c.fillRect(3.3, 9.7, 60.4, 31.1); },
            c => { const g = c.createLinearGradient(0, 0, 90, 70);
                g.addColorStop(0, 'rgba(255, 0, 0, .8)'); g.addColorStop(1, 'blue');
                c.fillStyle = g; c.beginPath(); c.arc(48, 40, 30, 0, 7); c.fill(); },
            c => { c.clearRect(20, 20, 9, 12); },
            c => { c.save(); c.shadowColor = '#000'; c.shadowBlur = 6; c.shadowOffsetX = 3;
                c.strokeStyle = '#fff'; c.lineWidth = 5; c.beginPath(); c.moveTo(10, 70);
                c.lineTo(80, 12); c.stroke(); c.restore(); },
            c => { c.save(); c.shadowColor = 'rgba(0, 0, 0, .7)'; c.shadowBlur = 2.5;
                c.shadowOffsetY = 2; const g = c.createRadialGradient(40, 30, 2, 44, 34, 28);
                g.addColorStop(0, '#fe8'); g.addColorStop(1, 'rgba(90, 40, 10, .8)');
                c.fillStyle = g; c.beginPath(); c.arc(44, 34, 24, 0, 7); c.fill(); c.restore(); },
            c => { c.save(); c.globalCompositeOperation = 'multiply'; c.globalAlpha = .6;
                c.fillStyle = '#c84'; c.fillRect(30, 10, 40, 50);
                c.beginPath(); c.arc(60, 50, 22, 0, 7); c.fill(); c.restore(); },
            c => { c.save(); c.beginPath(); c.arc(40, 40, 33, 0, 7); c.clip();
                c.fillStyle = 'rgba(20, 30, 200, .5)'; c.fillRect(0, 0, 96, 44);
                c.fillRect(1.5, 40.5, 70, 20); c.restore(); },
            c => { c.save(); c.translate(50, 30); c.rotate(.4); c.fillStyle = '#0a0';
                c.fillRect(-20, -15, 40, 30); c.restore(); },
            c => { c.save(); c.setLineDash([5, 3]); c.strokeStyle = '#f0f'; c.lineWidth = 3;
                c.beginPath(); c.moveTo(0, 5); c.lineTo(96, 75); c.stroke(); c.restore(); },
            c => { c.fillStyle = '#fff'; c.fillRect(90, 70, 40, 40); c.fillRect(-9, -9, 12, 12); },
        ];
        for (const alpha of [true, false]) {
            const make = () => new OffscreenCanvas(96, 80).getContext('2d', {alpha});
            const read = c => c.getImageData(0, 0, 96, 80).data;
            const once = make(), later = make(), other = make();
            for (let round = 0; round < 3; round++) for (const step of steps) {
                step(once); read(once);
                step(later); step(other);
            }
            const expected = read(once);
            for (const context of [later, other]) {
                const actual = read(context);
                const at = actual.findIndex((value, index) => value !== expected[index]);
                if (at >= 0) throw Error(`alpha ${alpha}: byte ${at} is ${actual[at]}, not ${expected[at]}`);
            }
            if (!alpha && expected.some((value, index) => index % 4 === 3 && value !== 255))
                throw Error('an opaque canvas lost its alpha');
        }
        </script>"##,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}

#[test]
fn a_canvas_handed_over_or_resized_keeps_or_drops_its_waiting_paints() {
    let (_, outcome) = execute_html(
        r##"<script>
        const paint = c => { c.fillStyle = '#ff0000'; c.fillRect(0, 0, 300, 300); };
        const first = new OffscreenCanvas(300, 300), context = first.getContext('2d');
        paint(context);
        const bitmap = first.transferToImageBitmap();
        const second = new OffscreenCanvas(300, 300).getContext('2d');
        second.drawImage(bitmap, 0, 0);
        const seen = [...second.getImageData(299, 299, 1, 1).data].join();
        if (seen !== '255,0,0,255') throw Error('handed over ' + seen);
        const left = [...context.getImageData(5, 5, 1, 1).data].join();
        if (left !== '0,0,0,0') throw Error('left behind ' + left);
        paint(context); first.width = 300;
        const cleared = [...context.getImageData(5, 5, 1, 1).data].join();
        if (cleared !== '0,0,0,0') throw Error('resized ' + cleared);
        </script>"##,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}
