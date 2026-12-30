    class SourceBufferList extends EventTarget {
        constructor() {
            super();
            this.__items = [];
        }
        get length() { return this.__items.length; }
        item(index) { return this.__items[Number(index)] || null; }
        [Symbol.iterator]() { return this.__items[Symbol.iterator](); }
        __replace(items) {
            for (let index = 0; index < this.__items.length; index++) delete this[index];
            this.__items = [...items];
            for (let index = 0; index < this.__items.length; index++)
                Object.defineProperty(this, index, { configurable: true, get: () => this.__items[index] });
        }
    }

    // Live players append single audio frames and wait for each one.
    const MAX_EARLY_AUDIO_BYTES = 16 * 1024;
    const OVERLAP_TOLERANCE_SECONDS = 0.001;

    class SourceBuffer extends EventTarget {
        constructor(parent, type) {
            super();
            this.__parent = parent;
            this.__type = type;
            this.__chunks = [];
            this.__bytes = 0;
            this.__reservedBytes = 0;
            this.__hasMediaData = false;
            this.__completeBytes = 0;
            // Complete bytes whose append was confirmed before the other track let decoding start.
            this.__acceptedBytes = 0;
            this.__acceptedEnd = 0;
            this.__initializationLength = 0;
            this.__initializationBytes = null;
            this.__ranges = [];
            // The same for the video and the audio of a buffer that carries both.
            this.__trackRanges = { video: [], audio: [] };
            // Confirmed to the page, but still on the way to the decoder.
            this.__earlyRanges = [];
            // An append that starts once the decoder has taken the earlier data.
            this.__waitingUpdate = null;
            this.__operation = 0;
            this.__awaitingCommit = false;
            this.__updatingAppend = false;
            this.updating = false;
            this.__mode = 'segments';
            this.__sequence = new FragmentSequence();
            this.__timestampOffset = 0;
            this.appendWindowStart = 0;
            this.appendWindowEnd = Infinity;
        }
        get buffered() {
            this.__requireAttached();
            return new TimeRanges(timeRangesConstructionToken,
                mergeMediaRanges([...this.__ranges, ...this.__earlyRanges]));
        }
        get mode() { return this.__mode; }
        set mode(value) {
            value = String(value);
            if (value !== 'segments' && value !== 'sequence') return;
            this.__requireAttached();
            if (this.updating) throw new DOMException('The SourceBuffer is updating', 'InvalidStateError');
            if (this.__parent.readyState === 'ended') this.__parent.__reopen();
            if (value === 'sequence') this.__sequence.continueFromEnd();
            this.__mode = value;
        }
        get timestampOffset() { return this.__timestampOffset; }
        set timestampOffset(value) {
            value = Number(value);
            if (!Number.isFinite(value)) throw new TypeError('timestampOffset must be finite');
            this.__requireAttached();
            if (this.updating) throw new DOMException('The SourceBuffer is updating', 'InvalidStateError');
            this.__timestampOffset = value;
            if (this.__mode === 'sequence') this.__sequence.start = value;
        }
        appendBuffer(value) {
            this.__prepareUpdate();
            if (this.updating) throw new DOMException('The SourceBuffer is updating', 'InvalidStateError');
            let bytes = copyMediaBytes(value);
            if (!bytes) throw new TypeError('appendBuffer requires an ArrayBuffer or view');
            this.__parent.__evictPlayed(bytes.byteLength);
            this.__parent.__reserve(bytes.byteLength);
            this.__reservedBytes += bytes.byteLength;
            const appended = bytes;
            this.__beginUpdate(() => {
                this.__reservedBytes -= bytes.byteLength;
                bytes = this.__withoutRepeatedInitialization(bytes);
                this.__parent.__release(appended.byteLength - bytes.byteLength);
                this.__chunks.push(bytes);
                this.__bytes += bytes.byteLength;
                const parsed = completeMediaSegmentPrefix(this.__materialize());
                if (parsed.invalid) throw new DOMException(
                    'The appended ISO-BMFF byte stream is invalid',
                    'InvalidStateError'
                );
                const known = this.__completeBytes;
                this.__completeBytes = parsed.length;
                this.__initializationLength = parsed.initializationLength;
                this.__hasMediaData = parsed.hasMediaData;
                this.__placeFrom(known);
            }, appended);
        }
        abort() {
            this.__requireOpen();
            if (this.updating && !this.__updatingAppend)
                throw new DOMException('A range removal is in progress', 'InvalidStateError');
            const wasUpdating = this.updating;
            if (this.__parent.__element) traceMediaLifecycle(this.__parent.__element, 'buffer:abort');
            // MSE reset parser state runs even between appendBuffer calls. Preserve
            // accepted frames/configuration, but never splice a canceled partial mdat
            // into the next segment after a seek.
            // https://www.w3.org/TR/media-source-2/#sourcebuffer-reset-parser-state
            if (this.__initializationLength > 0)
                this.__initializationBytes = this.__materialize().slice(0, this.__initializationLength);
            this.__operation++;
            this.__awaitingCommit = false;
            this.__updatingAppend = false;
            this.updating = false;
            const accepted = this.__materialize().slice(0, this.__acceptedBytes);
            const parsed = completeMediaSegmentPrefix(accepted);
            this.__parent.__release(this.__reservedBytes + this.__bytes - accepted.byteLength);
            this.__reservedBytes = 0;
            this.__chunks = accepted.byteLength ? [accepted] : [];
            this.__bytes = accepted.byteLength;
            this.__completeBytes = parsed.length;
            this.__initializationLength = parsed.initializationLength;
            this.__hasMediaData = parsed.hasMediaData;
            this.appendWindowStart = 0;
            this.appendWindowEnd = Infinity;
            if (this.__mode === 'sequence') this.__sequence.continueFromEnd();
            if (wasUpdating) {
                queueBufferEvent(this, 'abort');
                queueBufferEvent(this, 'updateend');
            }
        }
        remove(start, end) {
            this.__requireAttached();
            if (this.updating) throw new DOMException('The SourceBuffer is updating', 'InvalidStateError');
            start = Number(start);
            end = Number(end);
            const duration = Number(this.__parent.duration);
            if (!Number.isFinite(duration) || !Number.isFinite(start) || start < 0
                || start > duration || Number.isNaN(end) || end <= start)
                throw new TypeError('remove requires an increasing finite time range');
            this.__prepareUpdate();
            this.__beginUpdate(() => {
                this.__cutRanges(start, end);
                this.__earlyRanges = cutMediaRanges(this.__earlyRanges, start, end);
                this.__removeWaiting(start, end);
                this.__parent.__bufferedChanged();
            });
        }
        // Drops the media that the decoder has not taken yet if all of it is in the range. The track
        // description stays: hls.js removes old media between that and the first frames.
        // https://www.w3.org/TR/media-source-2/#sourcebuffer-coded-frame-removal
        __removeWaiting(start, end) {
            if (!this.__hasMediaData || mediaTrackKind(this.__type) === 'muxed') return;
            const bytes = this.__materialize(), description = this.__initializationLength;
            const range = audioFragmentRange(description ? bytes : this.__initializationBytes || bytes,
                bytes.slice(0, this.__completeBytes));
            if (!range || range[0] < start || range[1] > end) return;
            this.__parent.__release(this.__completeBytes - description);
            this.__chunks = [bytes.slice(0, description), bytes.slice(this.__completeBytes)];
            this.__bytes -= this.__completeBytes - description;
            this.__completeBytes = description;
            this.__acceptedBytes = 0;
            this.__hasMediaData = false;
        }
        changeType(type) {
            if (!arguments.length) throw new TypeError('changeType requires a media type');
            type = mediaTypeString(type);
            this.__requireOpen();
            if (this.updating) throw new DOMException('The SourceBuffer is updating', 'InvalidStateError');
            if (!mediaSourceTypeSupported(type))
                throw new DOMException('The media type is not supported', 'NotSupportedError');
            this.__type = type;
        }
        __beginUpdate(apply, appended = null) {
            const append = appended !== null;
            this.updating = true;
            this.__updatingAppend = append;
            const operation = ++this.__operation;
            queueBufferEvent(this, 'updatestart');
            const run = () => {
                if (operation !== this.__operation || !this.updating) return;
                if (append && this.__needsNewBatch(appended)) {
                    this.__waitingUpdate = run;
                    return;
                }
                try {
                    apply();
                    if (append && this.__hasMediaData) {
                        // Coded-frame acceptance is asynchronous. updateend must observe the
                        // worker-acknowledged range, not merely a copy into the transfer queue.
                        this.__awaitingCommit = true;
                        this.__acceptEarly(operation);
                        queueMicrotask(() => this.__parent.__maybeCommit());
                        return;
                    }
                    this.__finishUpdate(operation);
                } catch (error) {
                    host('console', 'error', 'SourceBuffer update failed: ' + String(error));
                    this.__parent.__release(this.__reservedBytes);
                    this.__reservedBytes = 0;
                    this.__finishUpdate(operation, 'error');
                }
                this.__parent.__maybeCommit();
            };
            queueBufferTask(run);
        }
        // The decoder gets confirmed appends in one piece, which can have only one initialization
        // segment. Some players send theirs with every append: drop the copies.
        __withoutRepeatedInitialization(bytes) {
            const length = this.__startsInitialization(bytes)
                && completeMediaSegmentPrefix(bytes).initializationLength;
            return length && this.__isInitialization(bytes.subarray(0, length))
                ? bytes.slice(length) : bytes;
        }
        // Whether an append must wait until the decoder has taken the earlier data. A new
        // initialization segment describes only what follows it, and frames that overlap earlier
        // ones replace them. Nothing is taken before both tracks have started, so do not wait then.
        __needsNewBatch(bytes) {
            if (!this.__parent.__loadedState || !this.__acceptedBytes) return false;
            if (this.__startsInitialization(bytes)) {
                const length = completeMediaSegmentPrefix(bytes).initializationLength;
                if (!length || !this.__isInitialization(bytes.subarray(0, length))) return true;
            }
            const range = audioFragmentRange(
                this.__initializationLength ? this.__materialize() : this.__initializationBytes, bytes);
            const start = this.__mode === 'sequence' && this.__sequence.start !== null
                ? this.__sequence.start : range && range[0] + this.__timestampOffset;
            return Boolean(range) && start < this.__acceptedEnd - OVERLAP_TOLERANCE_SECONDS;
        }
        __startsInitialization(bytes) {
            return this.__acceptedBytes > 0 && this.__bytes === this.__completeBytes
                && bytes.byteLength >= 8
                && ['ftyp', 'moov'].includes(String.fromCharCode(...bytes.subarray(4, 8)));
        }
        __isInitialization(bytes) {
            const known = this.__initializationLength
                ? this.__materialize().subarray(0, this.__initializationLength)
                : this.__initializationBytes;
            return known?.byteLength === bytes.byteLength
                && known.every((byte, index) => byte === bytes[index]);
        }
        // On a busy page the worker's answer takes longer than a frame of sound lasts. A small audio
        // append is confirmed from its headers instead, and joins the others on their way.
        __acceptEarly(operation) {
            const pending = this.__completeBytes - this.__acceptedBytes;
            if (!this.__parent.__loadedState || mediaTrackKind(this.__type) !== 'audio'
                || pending > MAX_EARLY_AUDIO_BYTES
                || this.appendWindowStart > 0 || this.appendWindowEnd !== Infinity) return;
            const bytes = this.__materialize().slice(0, this.__completeBytes);
            const range = audioFragmentRange(
                this.__initializationLength ? bytes : this.__initializationBytes || bytes,
                bytes.slice(this.__acceptedBytes));
            if (!range) return;
            this.__earlyRanges = mergeMediaRanges([...this.__earlyRanges, range]);
            this.__acceptedBytes = this.__completeBytes;
            this.__acceptedEnd = range[1];
            this.__finishUpdate(operation);
        }
        __finishUpdate(operation, event = 'update') {
            if (operation !== this.__operation || !this.updating) return;
            this.updating = false;
            this.__awaitingCommit = false;
            this.__updatingAppend = false;
            queueBufferEvent(this, event);
            queueBufferEvent(this, 'updateend');
        }
        __requireOpen() {
            this.__requireAttached();
            if (this.__parent.readyState !== 'open')
                throw new DOMException('The MediaSource is not open', 'InvalidStateError');
        }
        __prepareUpdate() {
            this.__requireAttached();
            if (this.__parent.__element && mediaStateFor(this.__parent.__element).error)
                throw new DOMException('The media element has an error', 'InvalidStateError');
            if (this.__parent.readyState === 'closed')
                throw new DOMException('The MediaSource is closed', 'InvalidStateError');
            if (this.__parent.readyState === 'ended') this.__parent.__reopen();
        }
        // Moves the fragments behind `start` to their place on the timeline.
        __placeFrom(start) {
            const sequence = this.__mode === 'sequence';
            if (start === this.__completeBytes) return;
            const bytes = this.__materialize();
            moveFragments(this.__initializationLength ? bytes : this.__initializationBytes || bytes,
                bytes.subarray(start, this.__completeBytes), fragment => {
                    const offset = this.__sequence.place(fragment, this.__timestampOffset, sequence);
                    if (sequence) this.__timestampOffset = offset;
                    return offset;
                });
            this.__chunks = [bytes];
        }
        __materialize() { return concatMediaBytes(this.__chunks); }
        __requireAttached() {
            if (![...this.__parent.sourceBuffers].includes(this))
                throw new DOMException('The SourceBuffer has been removed', 'InvalidStateError');
        }
        __detach() {
            const updating = this.updating;
            this.__operation++;
            this.updating = this.__awaitingCommit = this.__updatingAppend = false;
            this.__parent.__release(this.__bytes + this.__reservedBytes);
            this.__bytes = this.__reservedBytes = this.__completeBytes = this.__acceptedBytes = 0;
            this.__initializationLength = 0;
            this.__chunks = [];
            this.__ranges = [];
            this.__trackRanges = { video: [], audio: [] };
            this.__earlyRanges = [];
            this.__initializationBytes = null;
            this.__hasMediaData = false;
            if (updating) {
                queueBufferEvent(this, 'abort');
                queueBufferEvent(this, 'updateend');
            }
        }
        // Complete media with its track description, which `abort()` and earlier transfers set aside.
        __withInitialization(ready) {
            return this.__initializationBytes && this.__initializationLength === 0
                ? concatMediaBytes([this.__initializationBytes, ready]) : ready;
        }
        __takeBytes() {
            const materialized = this.__materialize();
            const ready = materialized.slice(0, this.__completeBytes);
            const pending = materialized.slice(this.__completeBytes);
            // MSE initialization-segment receipt replaces the track description, including
            // AVC SPS/PPS. Later media-only appends must use the newest configuration.
            if (this.__initializationLength > 0)
                this.__initializationBytes = ready.slice(0, this.__initializationLength);
            const transfer = this.__withInitialization(ready);
            this.__parent.__release(ready.byteLength);
            this.__chunks = pending.byteLength ? [pending] : [];
            this.__bytes = pending.byteLength;
            this.__completeBytes = this.__acceptedBytes = 0;
            this.__initializationLength = 0;
            this.__hasMediaData = false;
            if (this.__waitingUpdate) queueBufferTask(this.__waitingUpdate);
            this.__waitingUpdate = null;
            return transfer;
        }
        __cutRanges(start, end) {
            this.__ranges = cutMediaRanges(this.__ranges, start, end);
            for (const kind of ['video', 'audio'])
                this.__trackRanges[kind] = cutMediaRanges(this.__trackRanges[kind], start, end);
        }
        // An append can end with more of one track than of the other. Only what both have plays.
        __setTracksBuffered(video, audio) {
            const known = this.__trackRanges;
            if (video[1] > video[0]) known.video = mergeMediaRanges([...known.video, video]);
            if (audio[1] > audio[0]) known.audio = mergeMediaRanges([...known.audio, audio]);
            for (const range of intersectMediaRanges(known.video, known.audio)) this.__setBuffered(...range);
        }
        __setBuffered(start, end) {
            start = Math.max(Number(start) || 0, this.appendWindowStart);
            end = Math.min(Number(end) || 0, this.appendWindowEnd);
            if (end > start) this.__ranges = mergeMediaRanges([...this.__ranges, [start, end]]);
            if (!this.__acceptedBytes) this.__earlyRanges = [];
            this.__parent.__bufferedChanged();
        }
    }
    installEventHandlerAttributes(SourceBuffer.prototype,
        ['updatestart', 'update', 'updateend', 'error', 'abort']);
