use super::*;

/// Draws the same shapes twice. Looking at one canvas after every call paints each shape at once;
/// the other keeps everything waiting until the end.
#[test]
fn waiting_paints_of_every_kind_give_the_pixels_of_painting_at_once() {
    let (_, outcome) = execute_html(
        r##"<script>
        const stamp = new OffscreenCanvas(32, 30).getContext('2d');
        stamp.fillStyle = 'rgba(240, 90, 20, .6)'; stamp.arc(16, 15, 13, 0, 7); stamp.fill();
        stamp.fillStyle = '#28f'; stamp.fillRect(10, 8, 9, 7);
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
            c => c.drawImage(stamp.canvas, 5, 9),
            c => { c.save(); c.translate(40, 30); c.rotate(.5); c.globalAlpha = .7;
                c.drawImage(stamp.canvas, 3, 4, 20, 22, -20, -18, 50, 44); c.restore(); },
            c => { c.save(); c.beginPath(); c.arc(50, 40, 25, 0, 7); c.clip();
                c.globalCompositeOperation = 'screen'; c.drawImage(stamp.canvas, 30, 20); c.restore(); },
            c => { c.save(); c.shadowColor = '#024'; c.shadowBlur = 4; c.shadowOffsetX = 2;
                c.drawImage(stamp.canvas, 50, 40); c.restore(); },
            c => c.drawImage(c.canvas, 0, 0, 50, 40, 30, 20, 60, 50),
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
fn a_waiting_image_keeps_the_pixels_its_source_had() {
    let (_, outcome) = execute_html(
        r##"<script>
        const make = () => new OffscreenCanvas(64, 64).getContext('2d');
        const target = make(), source = make();
        const seen = (x, y) => [...target.getImageData(x, y, 1, 1).data].join();
        source.fillStyle = '#ff0000'; source.fillRect(0, 0, 64, 64);
        target.drawImage(source.canvas, 0, 0);
        source.fillStyle = '#0000ff'; source.fillRect(0, 0, 64, 64);
        target.drawImage(source.canvas, 32, 0);
        source.canvas.width = 8;
        if (seen(4, 4) !== '255,0,0,255') throw Error('first ' + seen(4, 4));
        if (seen(40, 4) !== '0,0,255,255') throw Error('second ' + seen(40, 4));
        // Onto itself: the copy is of what was there before, also below the native size.
        target.drawImage(target.canvas, 16, 0);
        if (seen(20, 4) !== '255,0,0,255' || seen(47, 4) !== '255,0,0,255' || seen(48, 4) !== '0,0,255,255')
            throw Error('onto itself');
        const strip = make();
        for (let x = 0; x < 8; x++) { strip.fillStyle = 'rgb(' + x * 30 + ', 0, 0)'; strip.fillRect(x, 0, 1, 1); }
        strip.drawImage(strip.canvas, 0, 0, 8, 1, 1, 0, 8, 1);
        const row = [...strip.getImageData(0, 0, 9, 1).data].filter((_, index) => index % 4 === 0).join();
        if (row !== '0,0,30,60,90,120,150,180,210') throw Error('strip ' + row);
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
