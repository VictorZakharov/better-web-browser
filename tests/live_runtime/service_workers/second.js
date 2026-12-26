const {serviceWorker} = navigator, controller = serviceWorker.controller;
run('second visit', async () => {
    check('address', location.pathname, '/app/second');
    check('controlled from the start', controller?.state, 'activated');
    const registration = await within(serviceWorker.ready, 'ready');
    check('the active worker', registration.active === controller);
    const ask = async question => {
        const answer = within(once(serviceWorker, 'message'), question);
        controller.postMessage(question);
        return (await answer).data;
    };
    const about = await ask('hello');
    check('the only client', about.clients, [about.source]);
    if (!location.search) {
        // The server has another version by now. The browser can find it first by itself.
        const found = once(registration, 'updatefound');
        await within(registration.update(), 'update');
        if (!registration.installing && !registration.waiting) await within(found, 'updatefound');
        const next = registration.installing ?? registration.waiting;
        while (next.state !== 'installed') await within(once(next, 'statechange'), 'installed');
        check('the new version waits', [registration.waiting === next, serviceWorker.controller === controller],
            [true, true]);
        const changed = once(serviceWorker, 'controllerchange');
        next.postMessage('skip');
        await within(changed, 'new controller');
        check('the new version took over', [serviceWorker.controller === next, controller.state],
            [true, 'redundant']);
    }
});
