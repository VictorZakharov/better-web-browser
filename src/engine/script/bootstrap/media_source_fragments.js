    // Reads when the audio of an appended fragment starts and ends from its ISO-BMFF headers.
    // https://www.w3.org/TR/mse-byte-stream-format-isobmff/
    const mediaBoxes = (view, start, end) => {
        const boxes = [];
        while (start + 8 <= end) {
            const size = view.getUint32(start);
            if (size < 8 || start + size > end) return [];
            boxes.push({
                kind: String.fromCharCode(view.getUint8(start + 4), view.getUint8(start + 5),
                    view.getUint8(start + 6), view.getUint8(start + 7)),
                start: start + 8, end: start + size
            });
            start += size;
        }
        return boxes;
    };
    const mediaBox = (view, parent, ...path) => path.reduce((box, kind) => box
        && mediaBoxes(view, box.start, box.end).find(child => child.kind === kind), parent);
    const mediaDataView = bytes => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);

    const fragmentTrackTiming = bytes => {
        const view = mediaDataView(bytes), file = { start: 0, end: bytes.byteLength };
        const header = mediaBox(view, file, 'moov', 'trak', 'mdia', 'mdhd');
        if (!header) return null;
        const extension = mediaBox(view, file, 'moov', 'mvex', 'trex');
        return {
            timescale: view.getUint32(header.start + (view.getUint8(header.start) === 1 ? 20 : 12)),
            sampleDuration: extension ? view.getUint32(extension.start + 12) : 0
        };
    };
    const mediaTimescales = initialization => {
        const view = mediaDataView(initialization), scales = new Map();
        const movie = mediaBox(view, { start: 0, end: initialization.byteLength }, 'moov');
        for (const track of movie ? mediaBoxes(view, movie.start, movie.end) : []) {
            const header = track.kind === 'trak' && mediaBox(view, track, 'tkhd');
            const media = track.kind === 'trak' && mediaBox(view, track, 'mdia', 'mdhd');
            if (!header || !media) continue;
            scales.set(view.getUint32(header.start + (view.getUint8(header.start) === 1 ? 20 : 12)),
                view.getUint32(media.start + (view.getUint8(media.start) === 1 ? 20 : 12)));
        }
        return scales;
    };
    // Applies `timestampOffset` to whole fragments, in place.
    // https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-timestampoffset
    const offsetFragments = (initialization, bytes, seconds) => {
        const scales = mediaTimescales(initialization), view = mediaDataView(bytes);
        for (const fragment of mediaBoxes(view, 0, bytes.byteLength)) {
            if (fragment.kind !== 'moof') continue;
            for (const track of mediaBoxes(view, fragment.start, fragment.end)) {
                const header = track.kind === 'traf' && mediaBox(view, track, 'tfhd');
                const time = track.kind === 'traf' && mediaBox(view, track, 'tfdt');
                const scale = header && scales.get(view.getUint32(header.start + 4));
                if (!time || !scale) continue;
                const offset = Math.round(seconds * scale), start = time.start + 4;
                if (view.getUint8(time.start) === 1) {
                    const shifted = view.getBigUint64(start) + BigInt(offset);
                    view.setBigUint64(start, shifted > 0n ? shifted : 0n);
                } else view.setUint32(start, Math.min(0xffffffff, Math.max(0, view.getUint32(start) + offset)));
            }
        }
    };
    const trackRunDuration = (view, run, sampleDuration) => {
        const flags = view.getUint32(run.start) & 0xffffff, count = view.getUint32(run.start + 4);
        if (!(flags & 0x100)) return count * sampleDuration;
        const stride = 4 * [0x100, 0x200, 0x400, 0x800].filter(flag => flags & flag).length;
        let offset = run.start + 8 + (flags & 1 ? 4 : 0) + (flags & 4 ? 4 : 0), duration = 0;
        if (offset + count * stride > run.end) return 0;
        for (let index = 0; index < count; index++, offset += stride) duration += view.getUint32(offset);
        return duration;
    };
    // Returns `[start, end]` in seconds, or null when the headers do not tell.
    const audioFragmentRange = (initialization, bytes) => {
        const timing = fragmentTrackTiming(initialization);
        if (!timing?.timescale) return null;
        const view = mediaDataView(bytes);
        let first = Infinity, last = 0;
        for (const fragment of mediaBoxes(view, 0, bytes.byteLength)) {
            if (fragment.kind !== 'moof') continue;
            const header = mediaBox(view, fragment, 'traf', 'tfhd');
            const decodeTime = mediaBox(view, fragment, 'traf', 'tfdt');
            if (!header || !decodeTime) return null;
            const flags = view.getUint32(header.start) & 0xffffff;
            const offset = header.start + 8 + (flags & 1 ? 8 : 0) + (flags & 2 ? 4 : 0);
            const sampleDuration = flags & 8 ? view.getUint32(offset) : timing.sampleDuration;
            const start = view.getUint8(decodeTime.start) === 1
                ? Number(view.getBigUint64(decodeTime.start + 4)) : view.getUint32(decodeTime.start + 4);
            const track = mediaBox(view, fragment, 'traf');
            const duration = mediaBoxes(view, track.start, track.end)
                .filter(box => box.kind === 'trun')
                .reduce((sum, run) => sum + trackRunDuration(view, run, sampleDuration), 0);
            if (!duration) return null;
            first = Math.min(first, start);
            last = Math.max(last, start + duration);
        }
        return last > first ? [first / timing.timescale, last / timing.timescale] : null;
    };

    // Browsers join ranges whose gap is shorter than two frames, so that uneven timestamps do not
    // stop playback. This is two AAC frames.
    // https://www.w3.org/TR/media-source-2/#track-buffer-ranges
    const MAX_BRIDGED_GAP_SECONDS = 0.045;
    const mergeMediaRanges = ranges => {
        const merged = [];
        for (const range of [...ranges].sort((a, b) => a[0] - b[0])) {
            const previous = merged[merged.length - 1];
            if (previous && range[0] <= previous[1] + MAX_BRIDGED_GAP_SECONDS)
                previous[1] = Math.max(previous[1], range[1]);
            else merged.push([...range]);
        }
        return merged;
    };
    const cutMediaRanges = (ranges, start, end) => ranges.flatMap(([rangeStart, rangeEnd]) => {
        if (end <= rangeStart || start >= rangeEnd) return [[rangeStart, rangeEnd]];
        const kept = [];
        if (start > rangeStart) kept.push([rangeStart, Math.min(start, rangeEnd)]);
        if (end < rangeEnd) kept.push([Math.max(end, rangeStart), rangeEnd]);
        return kept;
    });
