    // One SourceBuffer can carry both tracks, as in Twitch's smaller pictures. The decoder takes
    // video and audio apart, so split the ISO-BMFF fragments into one stream for each.
    // https://www.w3.org/TR/mse-byte-stream-format-isobmff/
    const mediaBoxBytes = (kind, ...parts) => {
        const bytes = concatMediaBytes([new Uint8Array(8), ...parts]);
        mediaDataView(bytes).setUint32(0, bytes.byteLength);
        bytes.set([...kind].map(character => character.charCodeAt(0)), 4);
        return bytes;
    };
    const wholeMediaBox = (bytes, box) => bytes.subarray(box.start - 8, box.end);
    const trackHeaderId = (view, track) => {
        const header = mediaBox(view, track, 'tkhd');
        return header && view.getUint32(header.start + (view.getUint8(header.start) === 1 ? 20 : 12));
    };
    // The initialization segment with one track left in it.
    const trackInitialization = (bytes, view, movie, id) => {
        const kept = mediaBoxes(view, movie.start, movie.end).flatMap(box => {
            if (box.kind === 'trak') return trackHeaderId(view, box) === id ? [wholeMediaBox(bytes, box)] : [];
            if (box.kind !== 'mvex') return [wholeMediaBox(bytes, box)];
            return [mediaBoxBytes('mvex', ...mediaBoxes(view, box.start, box.end)
                .filter(child => child.kind !== 'trex' || view.getUint32(child.start + 4) === id)
                .map(child => wholeMediaBox(bytes, child)))];
        });
        return mediaBoxBytes('moov', ...kept);
    };
    const defaultSampleSize = (view, movie, id) => {
        const extension = mediaBox(view, movie, 'mvex');
        const defaults = extension && mediaBoxes(view, extension.start, extension.end)
            .find(box => box.kind === 'trex' && view.getUint32(box.start + 4) === id);
        return defaults ? view.getUint32(defaults.start + 16) : 0;
    };
    const readTrackFragmentHeader = (view, header, sampleSize) => {
        const flags = view.getUint32(header.start) & 0xffffff;
        let offset = header.start + 8;
        const base = flags & 1 ? Number(view.getBigUint64(offset)) : null;
        offset += (flags & 1 ? 8 : 0) + (flags & 2 ? 4 : 0) + (flags & 8 ? 4 : 0);
        return { flags, base, sampleSize: flags & 0x10 ? view.getUint32(offset) : sampleSize };
    };
    const trackRunBytes = (view, run, sampleSize) => {
        const flags = view.getUint32(run.start) & 0xffffff, count = view.getUint32(run.start + 4);
        if (!(flags & 0x200)) return count * sampleSize;
        const stride = 4 * [0x100, 0x200, 0x400, 0x800].filter(flag => flags & flag).length;
        let offset = run.start + 8 + (flags & 1 ? 4 : 0) + (flags & 4 ? 4 : 0) + (flags & 0x100 ? 4 : 0);
        if (offset + (count - 1) * stride + 4 > run.end) return 0;
        let size = 0;
        for (let index = 0; index < count; index++, offset += stride) size += view.getUint32(offset);
        return size;
    };
    // The header without its base data offset: sample data is then found from the `moof`.
    const relocatedFragmentHeader = (bytes, header, { flags }) => {
        const copy = bytes.slice(header.start, header.end);
        const next = flags & 1 ? concatMediaBytes([copy.subarray(0, 8), copy.subarray(16)]) : copy;
        mediaDataView(next).setUint32(0, ((flags & ~1) | 0x020000) >>> 0);
        return mediaBoxBytes('tfhd', next);
    };
    // One track of a `moof` with the sample data it points to, or null when that is not in `bytes`.
    const splitTrackFragment = (bytes, view, fragment, track, sampleSize) => {
        const children = mediaBoxes(view, track.start, track.end);
        const header = children.find(box => box.kind === 'tfhd');
        const defaults = readTrackFragmentHeader(view, header, sampleSize);
        // Windows rejects a fragment without its header.
        const sequence = mediaBox(view, fragment, 'mfhd');
        const heading = sequence ? wholeMediaBox(bytes, sequence) : mediaBoxBytes('mfhd', new Uint8Array(8));
        const parts = [], data = [];
        let cursor = null, written = 0;
        for (const box of children) {
            if (box.kind === 'tfhd') parts.push(relocatedFragmentHeader(bytes, header, defaults));
            if (box.kind === 'tfdt') parts.push(wholeMediaBox(bytes, box));
            if (box.kind !== 'trun') continue;
            // A track that has nothing in this fragment can still have an empty run.
            if (!view.getUint32(box.start + 4)) continue;
            const flags = view.getUint32(box.start) & 0xffffff;
            if (flags & 1) cursor = (defaults.base ?? fragment.start - 8) + view.getInt32(box.start + 8);
            const size = trackRunBytes(view, box, defaults.sampleSize);
            if (cursor === null || cursor < 0 || !size || cursor + size > bytes.byteLength) return null;
            data.push(bytes.subarray(cursor, cursor + size));
            const run = bytes.slice(box.start, box.end);
            const next = flags & 1 ? run
                : concatMediaBytes([run.subarray(0, 8), new Uint8Array(4), run.subarray(8)]);
            mediaDataView(next).setUint32(0, (view.getUint32(box.start) | 1) >>> 0);
            parts.push({ run: next, offset: written });
            cursor += size;
            written += size;
        }
        const lengths = heading.byteLength + parts.reduce((sum, part) => sum + (part.run ? part.run.byteLength + 8 : part.byteLength), 0);
        const boxes = parts.map(part => {
            if (!part.run) return part;
            // The headers of `moof` and `traf`, their contents, then the header of the `mdat`.
            mediaDataView(part.run).setInt32(8, 16 + lengths + 8 + part.offset);
            return mediaBoxBytes('trun', part.run);
        });
        return written ? [mediaBoxBytes('moof', heading, mediaBoxBytes('traf', ...boxes)), mediaBoxBytes('mdat', ...data)] : [];
    };
    // Returns `{ video, audio }`, where a track without samples is empty, or null when `bytes` is
    // not a fragmented stream with both tracks.
    const splitMuxedMedia = bytes => {
        const view = mediaDataView(bytes), top = mediaBoxes(view, 0, bytes.byteLength);
        const movie = top.find(box => box.kind === 'moov');
        // Without `mvex` this is a plain file, whose samples no fragment describes.
        if (!movie || !mediaBox(view, movie, 'mvex')) return null;
        const tracks = new Map();
        for (const track of mediaBoxes(view, movie.start, movie.end)) {
            const handler = track.kind === 'trak' && mediaBox(view, track, 'mdia', 'hdlr');
            if (!handler) continue;
            const type = String.fromCharCode(...bytes.subarray(handler.start + 8, handler.start + 12));
            const kind = { vide: 'video', soun: 'audio' }[type], id = trackHeaderId(view, track);
            if (kind && id && ![...tracks.values()].some(known => known.kind === kind))
                tracks.set(id, { kind, sampleSize: defaultSampleSize(view, movie, id), parts: [] });
        }
        if (tracks.size !== 2) return null;
        for (const fragment of top.filter(box => box.kind === 'moof')) {
            for (const box of mediaBoxes(view, fragment.start, fragment.end)) {
                const header = box.kind === 'traf' && mediaBox(view, box, 'tfhd');
                const track = header && tracks.get(view.getUint32(header.start + 4));
                if (!track) continue;
                const parts = splitTrackFragment(bytes, view, fragment, box, track.sampleSize);
                if (!parts) return null;
                track.parts.push(...parts);
            }
        }
        const result = {};
        for (const [id, track] of tracks)
            result[track.kind] = track.parts.length
                ? concatMediaBytes([...top.filter(box => box.kind === 'ftyp').map(box => wholeMediaBox(bytes, box)),
                    trackInitialization(bytes, view, movie, id), ...track.parts])
                : new Uint8Array();
        return result;
    };
    // `video/mp4; codecs="avc1.4d401e,mp4a.40.2"` as one type for each track.
    const splitMuxedType = type => {
        const codecs = (/codecs\s*=\s*"?([^";]*)/i.exec(type)?.[1] || '').split(',').map(codec => codec.trim());
        const isAudio = codec => /^mp4a/i.test(codec);
        return {
            video: 'video/mp4; codecs="' + codecs.filter(codec => !isAudio(codec)).join(',') + '"',
            audio: 'audio/mp4; codecs="' + codecs.filter(isAudio).join(',') + '"'
        };
    };
    const intersectMediaRanges = (left, right) => left.flatMap(([start, end]) =>
        right.flatMap(([otherStart, otherEnd]) => {
            const low = Math.max(start, otherStart), high = Math.min(end, otherEnd);
            return high > low ? [[low, high]] : [];
        }));
