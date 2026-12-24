    // Running transform and opacity effects are described to the host once per change. The browser
    // process then samples them for every frame it shows, also while this thread is busy.
    const compositedProperties = new Set(['opacity', 'transform', 'translate', 'rotate', 'scale']);
    const staleCompositedTargets = new Set();
    const compositedTargets = new WeakSet();
    const flattenFrames = (frames, underlying) => frames.flatMap(frame =>
        [frame.offset, String(frame.underlying ? underlying ?? '' : frame.value), frame.easing]);
    const describeAnimation = (animation, property, frames) => {
        const timing = animation.effect.__timing;
        const fillsBackwards = ['backwards', 'both'].includes(timing.fill);
        return [property, false, animation.__anchor + animation.timeline.originTime,
            animation.__holdTime, animation.playbackRate, timing.delay, animationDuration(timing),
            timing.iterations, timing.iterationStart, timing.direction, fillsBackwards,
            timing.easing, flattenFrames(frames, animation.__underlying.get(property))];
    };
    const describeTransition = (transition, property) => [property, true, transition.started, 0, 1,
        transition.delay, transition.duration, 1, 0, 'normal', true, transition.easing,
        [0, transition.from, 'linear', 1, transition.to, 'linear']];
    // Only the last effect in composite order shows, so a property is described when that one
    // covers its keyframes for as long as it runs.
    const animationSamplesAlone = (animation, covered) => {
        const timing = animation.effect.__timing;
        return animation.playState === 'running' && !animation.pending &&
            animation.playbackRate !== 0 && animation.timeline instanceof DocumentTimeline &&
            timing.endDelay === 0 &&
            (!covered || timing.delay <= 0 || ['backwards', 'both'].includes(timing.fill));
    };
    const syncCompositedEffects = target => {
        if (!staleCompositedTargets.delete(target)) return;
        const effects = new Map(), covered = new Set();
        const animations = [...documentAnimations].filter(animation =>
            animation.effect?.target === target && animation.replaceState !== 'removed')
            .sort(compareAnimationOrder);
        for (const animation of animations) {
            for (const [property, frames] of tracksForFrames(animation.effect.__frames)) {
                if (!compositedProperties.has(property)) continue;
                if (animationSamplesAlone(animation, covered.has(property)))
                    effects.set(property, describeAnimation(animation, property, frames));
                else effects.delete(property);
                covered.add(property);
            }
        }
        for (const [property, transition] of runningTransitions.get(target) ?? [])
            if (compositedProperties.has(property))
                effects.set(property, describeTransition(transition, property));
        if (!effects.size && !compositedTargets.has(target)) return;
        host('setCompositedEffects', nodeId(target), [...effects.values()]);
        if (effects.size) compositedTargets.add(target);
        else compositedTargets.delete(target);
    };
