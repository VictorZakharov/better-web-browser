use super::WINHTTP_ACCESS_TYPE_NO_PROXY;
use super::support::{LoopbackServer, TestRequest, TestResponse};
use crate::fetch::FetchRequest;
use crate::winhttp::HttpClient;
use std::io::Write;

const TEXT: &str = "compressed text ";

fn compressed_when_accepted(request: TestRequest) -> TestResponse {
    let accepted = request.headers.get("accept-encoding").cloned();
    if !accepted.is_some_and(|formats| formats.contains("gzip")) {
        return TestResponse::new(200, "not accepted");
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(TEXT.repeat(500).as_bytes()).unwrap();
    TestResponse::new(200, encoder.finish().unwrap()).header("Content-Encoding", "gzip")
}

fn fetch(change: impl FnOnce(&mut FetchRequest)) -> String {
    let server = LoopbackServer::start(compressed_when_accepted);
    let client = HttpClient::with_access_type(WINHTTP_ACCESS_TYPE_NO_PROXY).unwrap();
    let mut request = FetchRequest::navigation(&server.url("/")).unwrap();
    change(&mut request);
    let response = client.fetch(request).unwrap();
    String::from_utf8(response.body.as_bytes().to_vec()).unwrap()
}

#[test]
fn responses_are_requested_compressed_and_unpacked() {
    assert_eq!(fetch(|_| {}), TEXT.repeat(500));
}

#[test]
fn a_range_request_does_not_accept_compression() {
    let body = fetch(|request| request.headers.append("Range", "bytes=0-9").unwrap());
    assert_eq!(body, "not accepted");
}

/// A page does work for every chunk, so a large body must not arrive in 8 KiB pieces.
#[test]
fn a_large_body_arrives_in_large_chunks() {
    if !crate::winhttp::client::receive::receives_whole_chunks() {
        return;
    }
    let server = LoopbackServer::start(|_| TestResponse::new(200, vec![b'x'; 4 << 20]));
    let client = HttpClient::with_access_type(WINHTTP_ACCESS_TYPE_NO_PROXY).unwrap();
    let request = FetchRequest::navigation(&server.url("/")).unwrap();
    let mut response = client.fetch_stream(request).unwrap();
    let (mut bytes, mut chunks) = (0, 0);
    while let Some(chunk) = response.next_chunk().unwrap() {
        bytes += chunk.len();
        chunks += 1;
    }
    assert_eq!(bytes, 4 << 20);
    assert!(chunks < 256, "{chunks} chunks");
}
