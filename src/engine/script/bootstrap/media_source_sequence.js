    // Times of appended fragments, for `timestampOffset` and `mode = 'sequence'`.
    // https://www.w3.org/TR/media-source-2/#sourcebuffer-coded-frame-processing
    const TRUN_DURATION = 0x100, TRUN_COMPOSITION_OFFSET = 0x800;

    // The samples of one track run: how long each lasts and where its composition offset is stored.
    const trackRunSamples = (view, run, defaultDuration) => {
        const flags = view.getUint32(run.start) & 0xffffff, count = view.getUint32(run.start + 4);
        const fields = [TRUN_DURATION, 0x200, 0x400, TRUN_COMPOSITION_OFFSET].filter(flag => flags & flag);
        const first = run.start + 8 + (flags & 1 ? 4 : 0) + (flags & 4 ? 4 : 0);
        const stride = 4 * fields.length, signed = view.getUint8(run.start) !== 0, samples = [];
        if (first + count * stride > run.end) return samples;
        if (!stride) return count ? [{ duration: count * defaultDuration, last: defaultDuration,
            composition: 0, position: 0 }] : samples;
        for (let index = 0; index < count; index++) {
            const start = first + index * stride;
            const position = flags & TRUN_COMPOSITION_OFFSET ? start + stride - 4 : 0;
            const duration = flags & TRUN_DURATION ? view.getUint32(start) : defaultDuration;
            samples.push({
                duration, last: duration, position,
                composition: !position ? 0 : signed ? view.getInt32(position) : view.getUint32(position)
            });
        }
        return samples;
    };

    // One track of a fragment in units of its timescale. `presentation` is that of the first sample.
    const trackFragment = (view, track, scales, defaultDuration) => {
        const header = mediaBox(view, track, 'tfhd'), time = mediaBox(view, track, 'tfdt');
        const scale = header && scales.get(view.getUint32(header.start + 4));
        if (!time || !scale) return null;
        const flags = view.getUint32(header.start) & 0xffffff;
        const durationAt = header.start + 8 + (flags & 1 ? 8 : 0) + (flags & 2 ? 4 : 0);
        const duration = flags & 8 ? view.getUint32(durationAt) : defaultDuration;
        const runs = mediaBoxes(view, track.start, track.end).filter(box => box.kind === 'trun');
        const samples = runs.flatMap(run => trackRunSamples(view, run, duration));
        const decode = view.getUint8(time.start) === 1
            ? Number(view.getBigUint64(time.start + 4)) : view.getUint32(time.start + 4);
        let next = decode, earliest = Infinity, end = 0;
        for (const sample of samples) {
            earliest = Math.min(earliest, next + sample.composition);
            end = Math.max(end, next + sample.composition + sample.duration);
            next += sample.duration;
        }
        const last = samples.length ? samples[samples.length - 1].last : 0;
        return {
            time, scale, runs, samples, decode, earliest, end, last,
            lastDecode: next - last, presentation: decode + (samples[0]?.composition || 0)
        };
    };

    const moveTrackFragment = (view, fragment, seconds) => {
        const target = fragment.decode + Math.round(seconds * fragment.scale);
        const start = fragment.time.start + 4;
        if (view.getUint8(fragment.time.start) === 1) view.setBigUint64(start, BigInt(Math.max(0, target)));
        else view.setUint32(start, Math.min(0xffffffff, Math.max(0, target)));
        // Frames that are shown after they are decoded can have a decode time before zero, which the
        // file format cannot store. Take the difference from their composition offsets instead.
        const earliest = fragment.earliest - fragment.decode;
        const missing = Math.min(-target, earliest);
        if (!(missing > 0) || !fragment.samples.every(sample => sample.position)) return;
        for (const run of fragment.runs) view.setUint8(run.start, 1);
        for (const sample of fragment.samples) view.setInt32(sample.position, sample.composition - missing);
    };

    // Moves whole fragments in place. `place` gets the first track of each one and returns the
    // number of seconds to add.
    const moveFragments = (initialization, bytes, place) => {
        const scales = mediaTimescales(initialization), view = mediaDataView(bytes);
        const defaultDuration = fragmentTrackTiming(initialization)?.sampleDuration || 0;
        for (const fragment of mediaBoxes(view, 0, bytes.byteLength)) {
            if (fragment.kind !== 'moof') continue;
            const tracks = mediaBoxes(view, fragment.start, fragment.end)
                .filter(box => box.kind === 'traf')
                .map(track => trackFragment(view, track, scales, defaultDuration)).filter(Boolean);
            if (!tracks.length) continue;
            const seconds = place(tracks[0]);
            if (seconds) for (const track of tracks) moveTrackFragment(view, track, seconds);
        }
    };

    // Where a SourceBuffer in `sequence` mode puts what is appended next: at `start` if that is set,
    // otherwise right behind the frames before it.
    class FragmentSequence {
        constructor() {
            this.start = null;
            this.end = 0;
            this.lastDecode = null;
            this.lastDuration = 0;
        }
        continueFromEnd() {
            this.start = this.end;
            this.lastDecode = null;
        }
        // Returns the new timestamp offset. The `segments` mode only keeps track of the end.
        place(fragment, offset, sequence) {
            const decode = fragment.decode / fragment.scale, last = this.lastDecode;
            if (sequence && last !== null && (decode < last || decode - last > 2 * this.lastDuration))
                this.continueFromEnd();
            if (sequence && this.start !== null) {
                offset = this.start - fragment.presentation / fragment.scale;
                this.end = this.start;
                this.start = null;
            }
            this.lastDecode = fragment.lastDecode / fragment.scale;
            this.lastDuration = fragment.last / fragment.scale;
            this.end = Math.max(this.end, fragment.end / fragment.scale + offset);
            return offset;
        }
    }
