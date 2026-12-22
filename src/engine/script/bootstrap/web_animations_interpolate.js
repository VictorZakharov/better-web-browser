    const cubicAnimationValue = (a, b, c, t) =>
        ((1 - t) ** 3 * 0) + 3 * (1 - t) ** 2 * t * a +
        3 * (1 - t) * t * t * b + t ** 3;
    const cubicAnimationEasing = (x1, y1, x2, y2, progress) => {
        if (progress < 0) {
            const slope = x1 > 0 ? y1 / x1 : x2 > 0 ? y2 / x2 : 1;
            return progress * slope;
        }
        if (progress > 1) {
            const slope = x2 < 1 ? (1 - y2) / (1 - x2) :
                x1 < 1 ? (1 - y1) / (1 - x1) : 1;
            return 1 + (progress - 1) * slope;
        }
        let low = 0, high = 1;
        for (let step = 0; step < 18; step++) {
            const middle = (low + high) / 2;
            if (cubicAnimationValue(x1, x2, 0, middle) < progress) low = middle;
            else high = middle;
        }
        return cubicAnimationValue(y1, y2, 0, (low + high) / 2);
    };
    const animationEasingBuiltins = {
        __proto__: null,
        ease: [0.25, 0.1, 0.25, 1], 'ease-in': [0.42, 0, 1, 1],
        'ease-out': [0, 0, 0.58, 1], 'ease-in-out': [0.42, 0, 0.58, 1]
    };
    const animationEasingProgress = (name, progress) => {
        if (name === 'linear') return progress;
        if (name.startsWith('linear(')) {
            const points = parseLinearAnimationEasing(name);
            if (!points) return progress;
            if (points.length === 1) return points[0].y;
            // At a discontinuity, CSS Easing selects the last matching point.
            for (let index = points.length - 1; index >= 0; index--)
                if (points[index].x === progress) return points[index].y;
            let first = 0, last = 1;
            if (progress < points[0].x) [first, last] = [0, 1];
            else if (progress > points.at(-1).x)
                [first, last] = [points.length - 2, points.length - 1];
            else for (let index = 1; index < points.length; index++) {
                if (progress < points[index].x) {
                    first = index - 1; last = index; break;
                }
            }
            const a = points[first], b = points[last];
            if (a.x === b.x) return progress < a.x ? a.y : b.y;
            return a.y + (b.y - a.y) * (progress - a.x) / (b.x - a.x);
        }
        if (animationEasingBuiltins[name])
            return cubicAnimationEasing(...animationEasingBuiltins[name], progress);
        if (name === 'step-start') return 1;
        if (name === 'step-end') return Math.floor(progress);
        if (name.startsWith('cubic-bezier(')) {
            const values = name.slice(13, -1).split(',').map(Number);
            return cubicAnimationEasing(...values, progress);
        }
        const match = /^steps\(\s*(\d+)\s*(?:,\s*(\S+)\s*)?\)$/.exec(name);
        if (match) {
            const count = Number(match[1]);
            const position = match[2] ?? 'end';
            if (progress >= 1) return 1;
            const interval = Math.floor(progress * count);
            if (position === 'jump-none') return interval / (count - 1);
            if (position === 'jump-both') return (interval + 1) / (count + 1);
            return Math.min(1, (interval + (['start', 'jump-start'].includes(position) ? 1 : 0)) / count);
        }
        return progress;
    };
    // Timing is sampled statelessly. Interval endpoints are exclusive while
    // filling holds the final keyframe of an integral last iteration.
    // https://www.w3.org/TR/web-animations-1/#core-animation-effect-calculations
    const sampleAnimationTiming = (timing, currentTime) => {
        const unresolved = {progress: null, currentIteration: null};
        if (currentTime === null) return unresolved;
        const duration = animationDuration(timing);
        const activeDuration = animationActiveDuration(timing);
        const endTime = Math.max(0, timing.delay + activeDuration + timing.endDelay);
        const afterBoundary = Math.min(timing.delay + activeDuration, endTime);
        const phase = currentTime < Math.min(timing.delay, endTime) ? 'before' :
            currentTime >= afterBoundary ? 'after' : 'active';
        let activeTime;
        if (phase === 'before') {
            if (!['backwards', 'both'].includes(timing.fill)) return unresolved;
            activeTime = Math.max(currentTime - timing.delay, 0);
        } else if (phase === 'after') {
            if (!['forwards', 'both'].includes(timing.fill)) return unresolved;
            activeTime = Math.max(Math.min(currentTime - timing.delay, activeDuration), 0);
        } else activeTime = currentTime - timing.delay;
        const overall = (duration === 0 ? phase === 'before' ? 0 : timing.iterations :
            activeTime / duration) + timing.iterationStart;
        let simple = (overall === Infinity ? timing.iterationStart : overall) % 1;
        if (simple === 0 && phase !== 'before' && activeTime === activeDuration &&
            timing.iterations !== 0) simple = 1;
        const currentIteration = phase === 'after' && timing.iterations === Infinity ?
            Infinity : Math.max(0, Math.floor(overall) - (simple === 1 ? 1 : 0));
        const reversed = timing.direction === 'reverse' ||
            (timing.direction === 'alternate' && currentIteration % 2 === 1) ||
            (timing.direction === 'alternate-reverse' && currentIteration % 2 === 0);
        const directed = reversed ? 1 - simple : simple;
        return {progress: animationEasingProgress(timing.easing, directed), currentIteration};
    };
    const sampleAnimationProgress = (timing, currentTime) =>
        sampleAnimationTiming(timing, currentTime).progress;
    const animationNumber = /^([+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)([a-z%]*)$/i;
    const animationColor = source => {
        const normalized = String(host('normalizeCssColor', source));
        const parts = normalized.split('\x1f');
        return parts.length === 5 ? parts.slice(1).map(Number) : null;
    };
    const interpolateAnimationValue = (property, from, to, progress) => {
        // Easing output is not restricted to [0,1]. Numeric properties can
        // extrapolate, while unsupported discrete types hold their endpoint.
        // https://www.w3.org/TR/web-animations-1/#the-effect-value-of-a-keyframe-effect
        if (property === 'transform') {
            const transform = interpolateAnimationTransform(from, to, progress);
            if (transform !== null) return transform;
        }
        if (property === 'translate') {
            const value = host('interpolateCssTranslate', from, to, progress);
            if (value !== null) return value;
        }
        if (property === 'scale' || property === 'rotate') {
            const value = host(property === 'scale' ? 'interpolateCssScale' : 'interpolateCssRotate', from, to, progress);
            if (value !== null) return value;
        }
        if (property === 'clip-path') {
            const value = host('interpolateCssClipPath', from, to, progress);
            if (value !== null) return value;
        }
        const first = animationNumber.exec(String(from).trim());
        const last = animationNumber.exec(String(to).trim());
        if (first && last && first[2] === last[2]) {
            const value = Number(first[1]) + (Number(last[1]) - Number(first[1])) * progress;
            return String(Math.round(value * 10000) / 10000) + first[2];
        }
        if (progress <= 0) return from;
        if (progress >= 1) return to;
        if (property.includes('color') || property === 'fill' || property === 'stroke') {
            const a = animationColor(from), b = animationColor(to);
            if (a && b) {
                const alphaA = a[3] / 255, alphaB = b[3] / 255;
                const alpha = alphaA + (alphaB - alphaA) * progress;
                const channel = index => alpha === 0 ? 0 : Math.round(
                    (a[index] * alphaA * (1 - progress) + b[index] * alphaB * progress) / alpha);
                return `rgba(${channel(0)}, ${channel(1)}, ${channel(2)}, ${alpha})`;
            }
        }
        // CSS Transitions §4: properties without a supported interpolation use
        // a discrete switch at the 50% midpoint, not an invented numeric blend.
        return progress < 0.5 ? from : to;
    };
    const animationUnderlyings = effect => {
        const target = effect.target, values = new Map();
        if (!target) return values;
        const style = getComputedStyle(target);
        for (const frame of effect.__frames) for (const property of frame.values.keys()) {
            if (!values.has(property)) values.set(property, style.getPropertyValue(property));
        }
        return values;
    };
    // A keyframe list is replaced, never edited, so it is split into one track per property
    // once. An end the keyframes leave open takes the underlying value when sampled.
    const animationTracks = new WeakMap();
    const tracksForFrames = keyframes => {
        let tracks = animationTracks.get(keyframes);
        if (tracks) return tracks;
        tracks = new Map();
        for (const frame of keyframes) for (const [property, value] of frame.values) {
            let track = tracks.get(property);
            if (!track) tracks.set(property, track = []);
            track.push({ offset: frame.computedOffset, value, easing: frame.easing });
        }
        for (const track of tracks.values()) {
            if (track[0].offset > 0) track.unshift({ offset: 0, underlying: true, easing: 'linear' });
            if (track.at(-1).offset < 1) track.push({ offset: 1, underlying: true, easing: 'linear' });
        }
        animationTracks.set(keyframes, tracks);
        return tracks;
    };
    const sampleAnimationValues = (effect, progress, underlying) => {
        const values = new Map();
        if (progress === null || !effect?.target) return values;
        for (const [property, frames] of tracksForFrames(effect.__frames)) {
            const valueOf = frame => frame.underlying ? underlying.get(property) ?? '' : frame.value;
            let start = frames[0], end = frames[1] ?? frames[0];
            for (let index = 1; index < frames.length; index++) {
                if (progress <= frames[index].offset) {
                    start = frames[index - 1]; end = frames[index]; break;
                }
                if (index === frames.length - 1) {
                    start = frames[index - 1]; end = frames[index];
                }
            }
            const segment = end.offset === start.offset ? 1 :
                (progress - start.offset) / (end.offset - start.offset);
            const eased = animationEasingProgress(start.easing, segment);
            values.set(property, interpolateAnimationValue(property, valueOf(start), valueOf(end), eased));
        }
        return values;
    };
