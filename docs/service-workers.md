# Shared workers and service workers

Both kinds of worker serve several pages and outlive each of them, so neither can live in a page's
renderer. The browser process owns them ([`worker_services`](../src/windows_app/worker_services.rs))
and runs them in one hidden renderer per origin, in the same AppContainer sandbox and under the same
Job limits as a tab's renderer. The behavior follows the
[HTML Standard](https://html.spec.whatwg.org/multipage/workers.html#shared-workers) and
[Service Workers](https://w3c.github.io/ServiceWorker/).

## Who decides what

| Part | Owner |
|---|---|
| Registrations, clients, controllers, lifecycle states | Browser process, under one lock that is never held while waiting |
| Downloading and comparing service worker scripts | Browser job threads, one job at a time per origin |
| Running worker script, `ExtendableEvent` promises, `FetchEvent` responses | Threads of the hidden renderer |
| `SharedWorker`, `navigator.serviceWorker` and their objects | The page's script host, as a mirror of what the browser sent |

A renderer names its own client by number only. The browser resolves the number to the committed
Fetch client and takes the origin, URL and policy from there, so a page cannot register, message or
list anything of another origin. Secure contexts and `worker-src` are checked in the browser too.

## Messages

`WorkerServiceRequest` (renderer to browser) and `WorkerServiceUpdate` (browser to renderer) carry
one bounded JSON payload each. A page addresses its channel, and a hidden renderer addresses the run
of a worker. A stopped worker that starts again gets a new run number, so late messages of an old
run have no receiver. Ports between a page and a worker are pairs of endpoints that the browser
relays; structured data crosses it in serialized form.

## Requests

Each request of a controlled client is offered to the active worker before the network, and so is a
navigation to an address in a registration's scope.

- A worker without a `fetch` listener is skipped, and one that cannot start leaves its pages to the
  network. A worker that fails after it has received the request produces a network error.
- The page's content security policy is checked before the worker's answer is used.
- A service worker's own requests are not intercepted. A shared worker is a client like any other.
- The worker receives only the metadata of an opaque response. The browser keeps its content for up
  to 60 seconds under a single-use token, and gives it to the page when the worker answers with
  that response. Only a `no-cors` request accepts one.

## Lifecycle

A registration stores the exact scripts it was installed with, imports included, in
`service-workers.json` in the profile. Later starts use only those, so a worker runs offline and
cannot change by itself. An update downloads the script again, compares it and its imports byte for
byte, and installs a new version only when something differs. Updates are looked for on
`register()`, on `update()`, and about a second after a page in the scope was opened.

Service workers stop after 30 seconds without events and start again on demand. An event may take
5 minutes, and a start 60 seconds. A shared worker ends with its last page. The hidden renderer ends
when no worker uses it.

## Limits and gaps

- Push, notifications from a worker, background sync and navigation preload are not implemented.
- `clients.openWindow()`, `WindowClient.focus()` and `WindowClient.navigate()` reject.
- Only the first address of a navigation is offered to a worker, not those it is redirected to.
- An opaque response that was stored in a cache comes from the network again when it is used.
- Embedded frames can be controlled, but have no `navigator.serviceWorker` yet, for the same reason
  that they have no `caches`: their complete secure-context calculation is still open.
- `BroadcastChannel` and console output of these workers do not reach pages or the diagnostics.
- An origin can have 64 registrations, and a service worker 16 MiB of scripts. The
  [CacheStorage quotas](cache-storage.md) also apply to what a worker precaches.
