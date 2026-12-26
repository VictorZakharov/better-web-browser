// Speech recognition by the recogniser of Windows, which the browser process runs. The sound comes
// from a track: the page's own, or the microphone after the usual question to the user.
// https://webaudio.github.io/web-speech-api/#speechreco-section
(() => {
    'use strict';
    const devices = globalThis.__devices;
    if (!devices) return;
    const {dictionary, encode, expose, fail, fire, guard, handlers, integer, listen, readers, request, slot,
        slots, token} = devices;
    const {watchers} = globalThis.__mediaTracks;
    const doc = document, media = navigator.mediaDevices;
    const askForMicrophone = media.getUserMedia.bind(media);
    // How much sound travels at a time, in milliseconds.
    const PACKET = 100;
    const ERRORS = ['no-speech', 'aborted', 'audio-capture', 'network', 'not-allowed', 'service-not-allowed',
        'language-not-supported', 'phrases-not-supported'];
    const ask = action => request('speech', action);
    // The page may ask in any case; a language that is known only from elsewhere still helps.
    const primary = tag => tag.toLowerCase().split('-')[0];
    let languages;
    const known = () => languages ??= ask({kind: 'languages'}).then(value => value.languages);
    const understands = async tag => (await known()).some(language => primary(language) === primary(tag));

    // A list that a page reads by index as well as through item().
    const list = Interface => (key, items) => {
        const result = new Interface(key);
        slots.set(result, {length: items.length, items});
        items.forEach((item, index) =>
            Object.defineProperty(result, index, {value: item, enumerable: true, configurable: true}));
        return result;
    };
    const item = function (index) { return slot(this).items[Number(index) >>> 0] ?? null; };

    class SpeechRecognitionAlternative {
        constructor(key, transcript, confidence) {
            guard(key);
            slots.set(this, {transcript, confidence});
        }
    }
    readers(SpeechRecognitionAlternative, ['transcript', 'confidence']);
    class SpeechRecognitionResult {
        constructor(key) { guard(key); }
        get isFinal() { return slot(this).final; }
        item(index) { return item.call(this, index); }
    }
    class SpeechRecognitionResultList {
        constructor(key) { guard(key); }
        item(index) { return item.call(this, index); }
    }
    for (const Interface of [SpeechRecognitionResult, SpeechRecognitionResultList]) {
        readers(Interface, ['length']);
        Object.defineProperty(Interface.prototype, Symbol.iterator,
            {value: Array.prototype.values, writable: true, configurable: true});
    }
    const makeResult = list(SpeechRecognitionResult), makeResults = list(SpeechRecognitionResultList);

    class SpeechRecognitionEvent extends Event {
        constructor(type, init) {
            super(type, init);
            init = dictionary(init, 'eventInitDict');
            if (!(init.results instanceof SpeechRecognitionResultList))
                throw new TypeError('results must be a SpeechRecognitionResultList');
            slots.set(this, {results: init.results,
                resultIndex: integer(init.resultIndex ?? 0, 0xffffffff, 'resultIndex')});
        }
    }
    readers(SpeechRecognitionEvent, ['resultIndex', 'results']);
    class SpeechRecognitionErrorEvent extends Event {
        constructor(type, init) {
            super(type, init);
            init = dictionary(init, 'eventInitDict');
            const error = String(init.error);
            if (!ERRORS.includes(error)) throw new TypeError(`'${error}' is not a SpeechRecognitionErrorCode`);
            slots.set(this, {error, message: String(init.message ?? '')});
        }
    }
    readers(SpeechRecognitionErrorEvent, ['error', 'message']);

    // Grammars left the specification without any browser having used them. Pages still make the
    // lists before they listen, so the lists exist; as elsewhere, they change nothing.
    class SpeechGrammar {
        constructor() { slots.set(this, {src: '', weight: 1}); }
    }
    for (const [name, convert] of [['src', String], ['weight', Math.fround]])
        Object.defineProperty(SpeechGrammar.prototype, name, {
            configurable: true, enumerable: true,
            get() { return slot(this)[name]; },
            set(value) { slot(this)[name] = convert(value); }
        });
    class SpeechGrammarList {
        constructor() { slots.set(this, {items: []}); }
        get length() { return slot(this).items.length; }
        item(index) { return item.call(this, index); }
        addFromURI(src, weight = 1) { add(this, new URL(src, doc.baseURI).href, weight); }
        addFromString(text, weight = 1) {
            add(this, 'data:application/xml,' + encodeURIComponent(String(text)), weight);
        }
    }
    const add = (grammars, src, weight) => {
        const {items} = slot(grammars), grammar = new SpeechGrammar();
        grammar.src = src;
        grammar.weight = weight;
        Object.defineProperty(grammars, items.length, {value: grammar, enumerable: true, configurable: true});
        items.push(grammar);
    };

    const sessions = new Map();
    let last = 0;
    class SpeechRecognition extends EventTarget {
        constructor() {
            super();
            slots.set(this, {grammars: new SpeechGrammarList(), lang: '', continuous: false,
                interimResults: false, maxAlternatives: 1, processLocally: false, session: null});
        }
        get grammars() { return slot(this).grammars; }
        set grammars(value) {
            if (!(value instanceof SpeechGrammarList))
                throw new TypeError('grammars must be a SpeechGrammarList');
            slot(this).grammars = value;
        }
        get maxAlternatives() { return slot(this).maxAlternatives; }
        set maxAlternatives(value) {
            slot(this).maxAlternatives = integer(value, 0xffffffff, 'maxAlternatives');
        }
        start(track) {
            const state = slot(this);
            if (track !== undefined) {
                if (!(track instanceof MediaStreamTrack))
                    throw new TypeError('audioTrack must be a MediaStreamTrack');
                if (track.kind !== 'audio' || track.readyState !== 'live')
                    fail('The track must be a live audio track.', 'InvalidStateError');
            }
            if (state.session) fail('Recognition has already started.', 'InvalidStateError');
            const session = state.session = {
                id: ++last, owner: this, track, borrowed: track !== undefined, results: [], packets: [],
                collected: 0, rate: 0, stopping: false, heard: false, sound: false, speech: false, error: null,
                continuous: state.continuous, interim: state.interimResults
            };
            sessions.set(session.id, session);
            const lang = state.lang || doc.documentElement?.lang || navigator.language;
            begin(session, lang, Math.min(Math.max(state.maxAlternatives, 1), 20));
        }
        stop() {
            const {session} = slot(this);
            if (session) finish(session);
        }
        abort() {
            const {session} = slot(this);
            if (!session) return;
            session.error ??= ['aborted', 'The page has stopped listening.'];
            cancel(session);
        }
        // Everything is recognised here, so where a page wants it done makes no difference.
        static async available(options) {
            return (await Promise.all(wanted(options).map(understands))).every(Boolean)
                ? 'available' : 'unavailable';
        }
        // Languages are installed in the settings of Windows, not by pages.
        static async install(options) {
            return (await Promise.all(wanted(options).map(understands))).every(Boolean);
        }
    }
    const wanted = options => {
        const {langs} = dictionary(options, 'options');
        if (langs === undefined || langs === null) throw new TypeError('langs is required');
        return [...langs].map(String);
    };
    for (const [name, convert] of [['lang', String], ['continuous', Boolean], ['interimResults', Boolean],
        ['processLocally', Boolean]])
        Object.defineProperty(SpeechRecognition.prototype, name, {
            configurable: true, enumerable: true,
            get() { return slot(this)[name]; },
            set(value) { slot(this)[name] = convert(value); }
        });
    handlers(SpeechRecognition, ['audiostart', 'soundstart', 'speechstart', 'speechend', 'soundend', 'audioend',
        'result', 'nomatch', 'error', 'start', 'end']);

    const tell = (session, type) => fire(session.owner, new Event(type));
    const begin = async (session, language, alternatives) => {
        try {
            session.track ??= (await askForMicrophone({audio: true})).getAudioTracks()[0];
            // The page may have changed its mind while the user was asked.
            if (session.closed && !session.borrowed) session.track.stop();
            if (session.stopping) return close(session);
            session.ended = () => finish(session);
            session.track.addEventListener('ended', session.ended);
            await ask({kind: 'start', session: session.id, language, alternatives});
            if (session.closed) return;
            session.running = true;
            tell(session, 'start');
            tell(session, 'audiostart');
            session.heard = true;
            if (session.finishing) finish(session);
            else flush(session);
        } catch (error) {
            const known = {NotAllowedError: 'not-allowed', SecurityError: 'not-allowed',
                NotFoundError: 'audio-capture', NotReadableError: 'audio-capture',
                NotSupportedError: 'language-not-supported'};
            session.error ??= [known[error.name] ?? 'service-not-allowed', error.message];
            close(session);
        }
    };
    // Sound that is still to come no longer counts, but what was said does.
    const finish = session => {
        if (session.stopping) return;
        if (!session.running) {
            session[session.ended ? 'finishing' : 'stopping'] = true;
            return;
        }
        flush(session);
        session.stopping = true;
        ask({kind: 'finish', session: session.id}).catch(() => close(session));
    };
    const cancel = session => {
        session.stopping = true;
        ask({kind: 'abort', session: session.id}).catch(() => {});
        // The events come later, as those of any other end.
        queueMicrotask(() => close(session));
    };
    const close = session => {
        if (session.closed) return;
        session.closed = true;
        sessions.delete(session.id);
        session.track?.removeEventListener('ended', session.ended);
        if (session.track && !session.borrowed) session.track.stop();
        if (session.speech) tell(session, 'speechend');
        if (session.sound) tell(session, 'soundend');
        if (session.heard) tell(session, 'audioend');
        slot(session.owner).session = null;
        if (session.error)
            fire(session.owner, new SpeechRecognitionErrorEvent('error',
                {error: session.error[0], message: session.error[1]}));
        tell(session, 'end');
    };

    const flush = session => {
        if (!session.running || !session.collected) return;
        const samples = new Uint8Array(session.collected);
        let offset = 0;
        for (const packet of session.packets) {
            samples.set(packet, offset);
            offset += packet.length;
        }
        session.packets = [];
        session.collected = 0;
        ask({kind: 'audio', session: session.id, rate: session.rate, samples: encode(samples)}).catch(error => {
            session.error ??= ['network', error.message];
            cancel(session);
        });
    };
    const mono = (pcm, channels, frames) => {
        if (channels === 1) return pcm.slice();
        const source = new DataView(pcm.buffer, pcm.byteOffset, pcm.byteLength);
        const result = new Uint8Array(frames * 2), target = new DataView(result.buffer);
        for (let frame = 0; frame < frames; frame++)
            target.setInt16(frame * 2,
                source.getInt16(frame * 4, true) + source.getInt16(frame * 4 + 2, true) >> 1, true);
        return result;
    };
    watchers.add((track, sequence, timestamp, rate, channels, frames, pcm) => {
        for (const session of sessions.values()) {
            if (session.track !== track || session.stopping) continue;
            if (session.rate !== rate) {
                flush(session);
                session.rate = rate;
            }
            const packet = mono(pcm, channels, frames);
            session.packets.push(packet);
            session.collected += packet.length;
            // A second at most waits for a recogniser that is still starting.
            while (session.collected > rate * 2) session.collected -= session.packets.shift().length;
            if (session.collected >= rate * 2 * PACKET / 1000) flush(session);
        }
    });

    listen('speech', ({session: id, progress}) => {
        const session = sessions.get(id);
        if (!session) return;
        if (progress === 'ended') close(session);
        else if (progress === 'noMatch') {
            if (session.continuous || !session.results.length)
                fire(session.owner, new SpeechRecognitionEvent('nomatch',
                    {results: makeResults(token, session.results)}));
        } else if (progress === 'noSpeech') {
            session.error ??= ['no-speech', 'Nobody has spoken.'];
            finish(session);
        } else if (progress.result) hear(session, progress.result);
        else {
            const [kind, start] = progress.startsWith('sound') ? ['sound', progress === 'soundStart']
                : ['speech', progress === 'speechStart'];
            if (session[kind] === start) return;
            session[kind] = start;
            tell(session, progress.toLowerCase());
        }
    });
    const hear = (session, {last: final, alternatives}) => {
        // One phrase is all that a page gets that does not listen continuously.
        if (session.complete || !final && !session.interim) return;
        const result = makeResult(token, alternatives.map(({transcript, confidence}) =>
            new SpeechRecognitionAlternative(token, transcript, confidence / 1000)));
        slot(result).final = final;
        // A guess makes way for the next one, and in the end for the words.
        const index = session.guessing ? session.results.length - 1 : session.results.length;
        session.results[index] = result;
        session.guessing = !final;
        if (final && !session.continuous) session.complete = true;
        fire(session.owner, new SpeechRecognitionEvent('result',
            {resultIndex: index, results: makeResults(token, session.results)}));
        if (session.complete) finish(session);
    };

    expose(SpeechGrammar, SpeechGrammarList, SpeechRecognition, SpeechRecognitionAlternative,
        SpeechRecognitionErrorEvent, SpeechRecognitionEvent, SpeechRecognitionResult,
        SpeechRecognitionResultList);
    // The names that pages have used for years.
    for (const Interface of [SpeechGrammar, SpeechGrammarList, SpeechRecognition, SpeechRecognitionErrorEvent,
        SpeechRecognitionEvent])
        Object.defineProperty(globalThis, 'webkit' + Interface.name,
            {value: Interface, writable: true, configurable: true});
})();
