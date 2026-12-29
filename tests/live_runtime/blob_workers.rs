//! Workers made from `blob:` URLs, as media players on other origins start theirs.

use super::support::*;
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

const POLICY: &str = "default-src 'self' 'unsafe-inline'; worker-src blob:";
const PAGE: &str = r#"<!doctype html>
<title>pending</title>
<style>html, body { margin: 0; background: rgb(220, 20, 20); } body { min-height: 100vh; }</style>
<script>
  const code = `
    importScripts('${location.origin}/library.js');
    let blocked = '';
    try { importScripts('http://other.invalid/library.js'); } catch (error) { blocked = error.name; }
    fetch('${location.origin}/data').then(response => response.text()).then(text => postMessage([
      library, text, blocked, location.protocol, self.origin === '${location.origin}'
    ].join('|')));`;
  const url = URL.createObjectURL(new Blob([code]));
  const worker = new Worker(url);
  URL.revokeObjectURL(url);
  worker.onerror = event => console.info('__BLOB_WORKER_DONE__', event.message);
  worker.onmessage = event => {
    if (event.data === 'imported|fetched|NetworkError|blob:|true')
      document.body.style.backgroundColor = 'rgb(17, 170, 34)';
    console.info('__BLOB_WORKER_DONE__', event.data);
  };
</script>"#;

#[test]
fn blob_worker_imports_and_fetches_under_the_policy_of_its_page() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback fixture");
    let address = listener.local_addr().expect("read fixture address");
    let server = thread::spawn(move || {
        serve_parallel_fixtures(listener, 3, |request| {
            if request.contains("GET /library.js ") {
                FixtureResponse::script("const library = 'imported';", Duration::ZERO)
            } else if request.contains("GET /data ") {
                FixtureResponse::html("fetched")
            } else {
                FixtureResponse::html(PAGE).header("Content-Security-Policy", POLICY)
            }
        })
    });
    let artifacts = TestArtifacts::new();
    let url = format!("http://{address}/");

    let mut child = hidden_benchmark_until(&url, &artifacts, "__BLOB_WORKER_DONE__");
    let status = wait_for_child(&mut child, Duration::from_secs(20));
    server
        .join()
        .expect("fixture server panicked")
        .expect("fixture server failed");
    assert!(status.success(), "hidden Breeze run failed: {status}");
    assert_green_capture(&artifacts, "the blob worker did not finish its work");
}
