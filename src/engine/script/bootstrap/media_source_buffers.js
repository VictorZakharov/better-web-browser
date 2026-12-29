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
            this.__initializationLength = 0;
            this.__initializationBytes = null;
            this.__ranges = [];
            // Confirmed to the page, but still on the way to the decoder.
            this.__earlyRanges = [];
            this.__operation = 0;
            this.__awaitingCommit = false;
            this.__updatingAppend = false;
            this.updating = false;
            this.mode = 'segments';
            this.timestampOffset = 0;
            this.appendWindowStart = 0;
            this.appendWindowEnd = Infinity;
        }
        get buffered() {
            this.__requireAttached();
            return new TimeRanges(timeRangesConstructionToken,
                mergeMediaRanges([...this.__ranges, ...this.__earlyRanges]));
        }
        appendBuffer(value) {
            this.__prepareUpdate();
            if (this.updating) throw new DOMException('The SourceBuffer is updating', 'InvalidStateError');
            const bytes = copyMediaBytes(value);
            if (!bytes) throw new TypeError('appendBuffer requires an ArrayBuffer or view');
            this.__parent.__evictPlayed(bytes.byteLength);
            this.__parent.__reserve(bytes.byteLength);
            this.__reservedBytes += bytes.byteLength;
            this.__beginUpdate(() => {
                this.__chunks.push(bytes);
                this.__bytes += bytes.byteLength;
                this.__reservedBytes -= bytes.byteLength;
                const parsed = completeMediaSegmentPrefix(this.__materialize());
                if (parsed.invalid) throw new DOMException(
                    'The appended ISO-BMFF byte stream is invalid',
                    'InvalidStateError'
                );
                this.__completeBytes = parsed.length;
                this.__initializationLength = parsed.initializationLength;
                this.__hasMediaData = parsed.hasMediaData;
            }, true);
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
            if (wasUpdating) {
                queueMediaEvent(this, 'abort');
                queueMediaEvent(this, 'updateend');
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
                this.__ranges = cutMediaRanges(this.__ranges, start, end);
                this.__earlyRanges = cutMediaRanges(this.__earlyRanges, start, end);
                if (!this.__ranges.length && !this.__earlyRanges.length) {
                    this.__parent.__release(this.__bytes);
                    this.__chunks = [];
                    this.__bytes = this.__acceptedBytes = 0;
                    this.__hasMediaData = false;
                }
                this.__parent.__bufferedChanged();
            });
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
        __beginUpdate(apply, append = false) {
            this.updating = true;
            this.__updatingAppend = append;
            const operation = ++this.__operation;
            queueMediaEvent(this, 'updatestart');
            queueMediaTask(() => {
                if (operation !== this.__operation || !this.updating) return;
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
            });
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
            this.__finishUpdate(operation);
        }
        __finishUpdate(operation, event = 'update') {
            if (operation !== this.__operation || !this.updating) return;
            this.updating = false;
            this.__awaitingCommit = false;
            this.__updatingAppend = false;
            queueMediaEvent(this, event);
            queueMediaEvent(this, 'updateend');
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
            this.__earlyRanges = [];
            this.__initializationBytes = null;
            this.__hasMediaData = false;
            if (updating) {
                queueMediaEvent(this, 'abort');
                queueMediaEvent(this, 'updateend');
            }
        }
        __takeBytes() {
            const materialized = this.__materialize();
            const ready = materialized.slice(0, this.__completeBytes);
            const pending = materialized.slice(this.__completeBytes);
            // MSE initialization-segment receipt replaces the track description, including
            // AVC SPS/PPS. Later media-only appends must use the newest configuration.
            if (this.__initializationLength > 0)
                this.__initializationBytes = ready.slice(0, this.__initializationLength);
            const transfer = this.__initializationBytes && this.__initializationLength === 0
                ? concatMediaBytes([this.__initializationBytes, ready])
                : ready;
            this.__parent.__release(ready.byteLength);
            this.__chunks = pending.byteLength ? [pending] : [];
            this.__bytes = pending.byteLength;
            this.__completeBytes = this.__acceptedBytes = 0;
            this.__initializationLength = 0;
            this.__hasMediaData = false;
            return transfer;
        }
        __setBuffered(start, end) {
            start = Math.max(Number(start) || 0, this.appendWindowStart);
            end = Math.min(Number(end) || 0, this.appendWindowEnd);
            if (end > start) this.__ranges = mergeMediaRanges([...this.__ranges, [start, end]]);
            if (!this.__acceptedBytes) this.__earlyRanges = [];
            this.__parent.__bufferedChanged();
        }
    }
    installEventHandlerAttributes(SourceBuffer.prototype);
