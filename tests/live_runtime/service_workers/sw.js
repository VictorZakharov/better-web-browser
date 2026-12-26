importScripts('/app/part.js');
const VERSION = 1;
addEventListener('install', event => event.waitUntil((async () => {
    const cache = await caches.open('app');
    await cache.addAll(['/app/cached.txt', '/checks.js']);
    const page = script => new Response('<!doctype html><title>pending</title>' +
        ['/checks.js', script].map(source => '<script src="' + source + '"></' + 'script>').join(''),
    {headers: {'content-type': 'text/html'}});
    await cache.put('/app/second', page('/app/second.js'));
    await cache.put('/app/offline.html', page('/app/offline.js'));
    await cache.put('/app/offline.js', new Response(`run('offline', async () => {
        check('controlled', navigator.serviceWorker.controller?.state, 'activated');
        check('import', await (await fetch('/app/synthetic')).text(), 'made by an imported script');
        check('network', await fetch('/app/network.txt').catch(error => error.name), 'TypeError');
        const registration = await navigator.serviceWorker.getRegistration();
        check('update', await registration.update().catch(error => error.name), 'TypeError');
        check('unregister', await registration.unregister());
        check('gone', await navigator.serviceWorker.getRegistration(), undefined);
        check('still controlled', await (await fetch('/app/cached.txt')).text(), 'cached text');
    })`, {headers: {'content-type': 'text/javascript'}}));
    if (VERSION === 1) await skipWaiting();
})()));
addEventListener('activate', event => event.waitUntil(clients.claim()));
let seen = null;
addEventListener('fetch', event => {
    const {request} = event, url = new URL(request.url);
    if (request.mode === 'navigate') seen = {resulting: event.resultingClientId, destination: request.destination,
        accept: request.headers.get('accept').includes('text/html')};
    const respond = {
        '/app/synthetic': () => new Response('made by ' + IMPORTED, {status: 201, headers: {'x-made': 'yes'}}),
        '/app/echo': async () => Response.json({method: request.method, body: await request.text(),
            header: request.headers.get('x-test'), client: event.clientId, mode: request.mode,
            destination: request.destination}),
        '/app/stream': () => new Response(new ReadableStream({
            async start(controller) {
                for (const part of ['one ', 'two ', 'three']) {
                    controller.enqueue(new TextEncoder().encode(part));
                    await new Promise(resolve => setTimeout(resolve, 20));
                }
                controller.close();
            }
        })),
        '/app/large': () => new Response(new Uint8Array(3000000).fill(7)),
        '/app/pass': () => fetch(request),
        '/app/broken': () => { throw new Error('broken on purpose'); },
        '/app/moved': () => Response.redirect('/app/cached.txt'),
        '/app/first-moved': () => Response.redirect('/app/second'),
        '/pixel.png': () => fetch(request)
    }[url.pathname];
    if (respond) return event.respondWith((async () => respond())());
    if (url.origin === location.origin && url.pathname !== '/app/network.txt')
        event.respondWith(caches.match(request).then(found => found ?? fetch(request)));
});
addEventListener('message', event => event.waitUntil((async () => {
    if (event.data === 'skip') return skipWaiting();
    if (event.data === 'seen') return event.source.postMessage(seen);
    if (event.data.port) return event.ports[0].postMessage('port reply');
    const all = await clients.matchAll({includeUncontrolled: true});
    event.source.postMessage({version: VERSION, source: event.source.id, type: event.source.type,
        clients: all.map(client => client.id), state: serviceWorker.state, scope: registration.scope,
        found: (await clients.get(event.source.id)).url, missing: await clients.get('nobody')});
})()));
