//! Shared and service workers, with real pages in a hidden browser. The pages in
//! `service_workers/` check themselves and put the result in their title.
use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("service_workers/", $name))
    };
}

/// Serves until dropped: how often a browser asks again for a worker's script is its own choice.
struct Site {
    address: std::net::SocketAddr,
    stop: Arc<AtomicBool>,
    server: Option<thread::JoinHandle<()>>,
}

impl Site {
    fn start(respond: impl Fn(&str) -> FixtureResponse + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind worker fixture");
        let address = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let server = thread::spawn(move || serve_until(&listener, &stopped, Arc::new(respond)));
        Self {
            address,
            stop,
            server: Some(server),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.server.take().unwrap().join();
    }
}

fn visit(url: &str, artifacts: &TestArtifacts) -> String {
    let arguments = ["--completion-marker", "__WORKERS_DONE__"];
    let mut browser = hidden_benchmark_with_reused_profile(url, artifacts, 100, &arguments);
    assert!(wait_for_child(&mut browser, Duration::from_secs(45)).success());
    fs::read_to_string(&artifacts.json).unwrap()
}

fn text(body: &str) -> FixtureResponse {
    FixtureResponse::resource(body, "text/plain", Duration::ZERO)
}

fn script(body: impl Into<String>) -> FixtureResponse {
    FixtureResponse::script(body, Duration::ZERO)
}

#[test]
fn pages_and_frames_share_one_worker_and_exchange_ports() {
    let site = Site::start(|path| match path {
        "/shared.html" => FixtureResponse::html(fixture!("shared.html")),
        "/shared-frame.html" => FixtureResponse::html(fixture!("shared-frame.html")),
        "/checks.js" => script(fixture!("checks.js")),
        "/shared.js" => script(fixture!("shared.js")),
        _ => text("missing").status(404, "Not Found"),
    });
    let report = visit(&site.url("/shared.html"), &TestArtifacts::new());
    assert!(report.contains("shared passed"), "{report}");
}

#[test]
fn a_service_worker_answers_requests_updates_and_works_without_its_server() {
    const PIXEL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
    let foreign =
        Site::start(|_| FixtureResponse::resource(PIXEL, "image/svg+xml", Duration::ZERO));
    let register = fixture!("register.html").replace("FOREIGN", &format!("'{}'", foreign.url("")));
    let visited = AtomicBool::new(false);
    let site = Site::start(move |path| match path {
        "/app/" => FixtureResponse::html(register.clone()),
        "/checks.js" => script(fixture!("checks.js")),
        "/app/part.js" => script(fixture!("part.js")),
        "/app/throws.js" => script("throw new Error('on purpose')"),
        "/app/second.js" => {
            visited.store(true, Ordering::Release);
            script(fixture!("second.js"))
        }
        "/app/sw.js" if visited.load(Ordering::Acquire) => {
            script(fixture!("sw.js").replace("VERSION = 1", "VERSION = 2"))
        }
        "/app/sw.js" => script(fixture!("sw.js")),
        "/app/cached.txt" => text("cached text"),
        "/app/network.txt" => text("network text"),
        "/app/pass" => text("from the server"),
        _ => text("missing").status(404, "Not Found"),
    });
    let artifacts = TestArtifacts::new();
    let report = visit(&site.url("/app/"), &artifacts);
    assert!(report.contains("second visit passed"), "{report}");

    // Another start of the browser, with nothing left at the address.
    let offline = site.url("/app/offline.html");
    drop(site);
    let report = visit(&offline, &artifacts);
    assert!(report.contains("offline passed"), "{report}");
}

fn serve_until(
    listener: &TcpListener,
    stop: &AtomicBool,
    respond: Arc<dyn Fn(&str) -> FixtureResponse + Send + Sync>,
) {
    listener.set_nonblocking(true).unwrap();
    let mut connections = Vec::new();
    while !stop.load(Ordering::Acquire) {
        let Ok((stream, _)) = listener.accept() else {
            thread::sleep(Duration::from_millis(5));
            continue;
        };
        let respond = Arc::clone(&respond);
        connections.push(thread::spawn(move || {
            // A browser may drop a request that its page no longer needs.
            let _ = serve_fixture_connection(stream, &|request| {
                let target = request.split(' ').nth(1).unwrap_or("/");
                respond(target.split('?').next().unwrap_or(target))
            });
        }));
    }
    for connection in connections {
        let _ = connection.join();
    }
}
