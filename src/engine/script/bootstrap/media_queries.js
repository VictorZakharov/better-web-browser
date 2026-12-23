    // CSSOM View gives each document a live, creation-ordered list of MediaQueryList objects.
    // Only a list with a change listener has to outlive the page's own references: an
    // unreachable list without one can never be observed again, and pages that call matchMedia
    // every frame create thousands. The bound covers the lists kept alive here.
    // https://drafts.csswg.org/cssom-view/#mediaquerylist
    const MAX_LISTENED_MEDIA_QUERY_LISTS = 4096;
    const MediaQueryListWeakRef = WeakRef;
    const derefMediaQueryList = Function.prototype.call.bind(WeakRef.prototype.deref);
    const mediaQueryListToken = {};
    const mediaQueryListState = new WeakMap();
    let trackedMediaQueryLists = [];
    let listenedMediaQueryLists = 0;
    let mediaQueryListsPruneAt = 256;
    mediaQueryListenerChanged = (target, type, change) => {
        if (type !== 'change') return;
        const state = mediaQueryListState.get(target);
        if (!state) return;
        const listened = state.listeners > 0;
        state.listeners += change;
        if (listened === state.listeners > 0) return;
        state.tracked.retained = listened ? null : target;
        listenedMediaQueryLists += listened ? -1 : 1;
    };

    class MediaQueryListEvent extends Event {
        constructor(type, init = {}) {
            super(type, init);
            init = init == null ? {} : Object(init);
            Object.defineProperties(this, {
                matches: { enumerable: true, value: !!init.matches },
                media: {
                    enumerable: true,
                    value: init.media === undefined ? '' : String(init.media)
                }
            });
        }
    }

    class MediaQueryList extends EventTarget {
        constructor(token, query) {
            super();
            if (token !== mediaQueryListToken) throw new TypeError('Illegal constructor');
            const media = host('mediaSerialize', query);
            const tracked = { reference: new MediaQueryListWeakRef(this), retained: null };
            mediaQueryListState.set(this, {
                media,
                matches: !!host('mediaMatches', media),
                listeners: 0,
                tracked
            });
            trackedMediaQueryLists.push(tracked);
        }
        get media() { return mediaQueryListState.get(this).media; }
        get matches() { return mediaQueryListState.get(this).matches; }
        addListener(callback) { this.addEventListener('change', callback); }
        removeListener(callback) { this.removeEventListener('change', callback); }
    }
    defineEventHandler(MediaQueryList.prototype, null, 'change');
    Object.defineProperty(MediaQueryList.prototype, Symbol.toStringTag,
        { configurable: true, value: 'MediaQueryList' });
    Object.defineProperty(MediaQueryListEvent.prototype, Symbol.toStringTag,
        { configurable: true, value: 'MediaQueryListEvent' });

    windowObject.MediaQueryList = MediaQueryList;
    windowObject.MediaQueryListEvent = MediaQueryListEvent;
    windowObject.matchMedia = function(query) {
        if (listenedMediaQueryLists >= MAX_LISTENED_MEDIA_QUERY_LISTS) {
            throw new DOMException(
                'This document created too many live media-query lists',
                'QuotaExceededError'
            );
        }
        if (trackedMediaQueryLists.length >= mediaQueryListsPruneAt) {
            trackedMediaQueryLists = trackedMediaQueryLists.filter(
                tracked => derefMediaQueryList(tracked.reference) !== undefined);
            mediaQueryListsPruneAt = Math.max(256, trackedMediaQueryLists.length * 2);
        }
        return new MediaQueryList(mediaQueryListToken, String(query));
    };

    // Update every matches state before invoking any callback. This is observable when two
    // equivalent lists inspect one another from their change listeners.
    const prepareMediaQueryChanges = () => {
        const changed = [];
        const results = new Map();
        for (const { reference } of trackedMediaQueryLists) {
            const list = derefMediaQueryList(reference);
            if (list === undefined) continue;
            const state = mediaQueryListState.get(list);
            let matches = results.get(state.media);
            if (matches === undefined)
                results.set(state.media, matches = !!host('mediaMatches', state.media));
            if (matches === state.matches) continue;
            state.matches = matches;
            changed.push(list);
        }
        return changed;
    };
    const dispatchMediaQueryChanges = changed => {
        for (const list of changed) {
            const state = mediaQueryListState.get(list);
            list.dispatchEvent(markTrusted(new MediaQueryListEvent('change', state)));
        }
    };
