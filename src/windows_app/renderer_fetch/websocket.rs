//! Browser-owned WebSocket transport; registry ownership is separate from WinHTTP I/O.

mod registry;
pub(in crate::windows_app) use registry::RendererWebSocketRegistry;

use super::super::{BrowserState, tabs::TabId};
use super::RendererFetchClient;
use better_web_browser::fetch::FetchSignal;
use better_web_browser::renderer_process::WebSocketEventSink;
use better_web_browser::renderer_protocol::{
    DocumentId, WebSocketCommand, WebSocketEvent, WebSocketEventKind, WebSocketOperation,
};
use better_web_browser::winhttp::{HttpClient, WebSocketConnection, WebSocketFrame};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

impl BrowserState {
    pub(in crate::windows_app) fn handle_websocket_command(
        &mut self,
        id: TabId,
        command: WebSocketCommand,
    ) {
        let context = self.tabs.get_mut(id).and_then(|tab| {
            tab.navigation
                .owns_document(command.document)
                .then(|| {
                    tab.renderer_session.as_ref().map(|session| {
                        (
                            tab.reader_url.clone(),
                            tab.document_fetch.signal(),
                            session.websocket_event_sink(command.document),
                            tab.renderer_websockets.clone(),
                            tab.renderer_fetches.clone(),
                        )
                    })
                })
                .flatten()
        });
        if let Some((document_url, signal, sink, registry, clients)) = context {
            submit_websocket_command(
                &registry,
                &clients,
                &document_url,
                Arc::clone(&self.http_client),
                signal,
                sink,
                command,
            );
        }
    }
}

pub(in crate::windows_app) fn submit_websocket_command(
    registry: &RendererWebSocketRegistry,
    clients: &super::RendererFetchRegistry,
    document_url: &str,
    http: Arc<HttpClient>,
    signal: FetchSignal,
    sink: WebSocketEventSink,
    command: WebSocketCommand,
) {
    match clients.resolve_client(command.document, document_url, command.client) {
        Ok(owner) => registry.command(command, owner, http, signal, sink),
        Err(_) => reject(command.document, command.socket_id, &sink),
    }
}

fn emit(sink: &WebSocketEventSink, key: (DocumentId, u64), kind: WebSocketEventKind) {
    let _ = sink.send(WebSocketEvent {
        document: key.0,
        socket_id: key.1,
        kind,
    });
}

fn emit_failure(sink: &WebSocketEventSink, key: (DocumentId, u64)) {
    emit(sink, key, WebSocketEventKind::Error);
    emit(
        sink,
        key,
        WebSocketEventKind::Close {
            code: 1006,
            reason: String::new(),
            clean: false,
        },
    );
}

pub(super) fn reject(document: DocumentId, socket_id: u64, sink: &WebSocketEventSink) {
    emit_failure(sink, (document, socket_id));
}

struct SocketJob {
    key: (DocumentId, u64),
    url: String,
    protocols: Vec<String>,
    owner: RendererFetchClient,
    client: Arc<HttpClient>,
    signal: FetchSignal,
    canceled: Arc<AtomicBool>,
    sink: WebSocketEventSink,
    receiver: mpsc::Receiver<WebSocketOperation>,
}

fn run_socket(job: SocketJob) {
    let SocketJob {
        key,
        url,
        protocols,
        owner,
        client,
        signal,
        canceled,
        sink,
        receiver,
    } = job;
    let stopped = || signal.is_aborted() || canceled.load(Ordering::Acquire);
    if stopped() {
        return;
    }
    let opened = client.open_websocket(
        &url,
        &owner.url,
        &owner.origin.serialize(),
        &owner.policy,
        &protocols,
    );
    if stopped() {
        return;
    }
    let Ok(opened) = opened else {
        emit_failure(&sink, key);
        return;
    };
    if let Ok(WebSocketOperation::Close { code, reason }) = receiver.try_recv() {
        let _ = opened.connection.shutdown(code, &reason);
        emit_failure(&sink, key);
        return;
    }
    let link = SocketLink {
        key,
        socket: Arc::new(opened.connection),
        closing: Arc::new(AtomicBool::new(false)),
        canceled,
        signal,
        sink,
    };
    let write_link = link.clone();
    let writer = std::thread::Builder::new()
        .name(format!("breeze-websocket-send-{}", key.1))
        .spawn(move || writer_loop(write_link, receiver));
    let Ok(writer) = writer else {
        link.fail();
        return;
    };
    if link.is_stopped() {
        let _ = writer.join();
        return;
    }
    link.emit(WebSocketEventKind::Open {
        protocol: opened.protocol,
    });
    receive_loop(&link);
    link.canceled.store(true, Ordering::Release);
    let _ = writer.join();
}

/// An open connection as its reading and writing threads share it.
#[derive(Clone)]
struct SocketLink {
    key: (DocumentId, u64),
    socket: Arc<WebSocketConnection>,
    closing: Arc<AtomicBool>,
    canceled: Arc<AtomicBool>,
    signal: FetchSignal,
    sink: WebSocketEventSink,
}

impl SocketLink {
    fn is_stopped(&self) -> bool {
        self.signal.is_aborted() || self.canceled.load(Ordering::Acquire)
    }

    fn emit(&self, kind: WebSocketEventKind) {
        emit(&self.sink, self.key, kind);
    }

    fn fail(&self) {
        emit_failure(&self.sink, self.key);
    }

    fn send(&self, binary: bool, data: &[u8]) -> Result<(), String> {
        if binary {
            self.socket.send_binary(data)
        } else {
            std::str::from_utf8(data)
                .map_err(|_| "WebSocket text is not UTF-8".to_string())
                .and_then(|text| self.socket.send_text(text))
        }
    }
}

fn receive_loop(link: &SocketLink) {
    while !link.is_stopped() {
        match link.socket.receive() {
            Ok(WebSocketFrame::Text(text)) => link.emit(WebSocketEventKind::Message {
                binary: false,
                data: text.into_bytes(),
            }),
            Ok(WebSocketFrame::Binary(data)) => {
                link.emit(WebSocketEventKind::Message { binary: true, data });
            }
            Ok(WebSocketFrame::Close { code, reason }) => {
                let already_closing = link.closing.swap(true, Ordering::AcqRel);
                // The peer's close frame still requires a reply. WinHTTP's
                // shutdown sends that frame unless we already sent our own.
                let replied = already_closing || link.socket.shutdown(code, &reason).is_ok();
                link.emit(WebSocketEventKind::Close {
                    code,
                    reason,
                    clean: replied,
                });
                break;
            }
            Err(_) => {
                if !link.is_stopped() {
                    link.fail();
                }
                break;
            }
        }
    }
}

fn writer_loop(link: SocketLink, receiver: mpsc::Receiver<WebSocketOperation>) {
    while !link.signal.is_aborted() {
        if link.canceled.load(Ordering::Acquire) {
            if !link.closing.load(Ordering::Acquire) {
                let _ = link.socket.shutdown(1001, "");
            }
            break;
        }
        match receiver.recv_timeout(Duration::from_millis(250)) {
            Ok(operation) => {
                if write_operation(&link, operation).is_break() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn write_operation(link: &SocketLink, operation: WebSocketOperation) -> ControlFlow<()> {
    match operation {
        WebSocketOperation::Send { binary, data } if !link.closing.load(Ordering::Acquire) => {
            if link.send(binary, &data).is_err() {
                if !link.closing.swap(true, Ordering::AcqRel) {
                    link.fail();
                }
                return ControlFlow::Break(());
            }
            // A successful native send retires these bytes from bufferedAmount.
            link.emit(WebSocketEventKind::Sent {
                bytes: data.len() as u32,
            });
        }
        WebSocketOperation::Close { code, reason } => {
            link.closing.store(true, Ordering::Release);
            if link.socket.shutdown(code, &reason).is_err() {
                link.fail();
            }
            return ControlFlow::Break(());
        }
        WebSocketOperation::Send { .. }
        | WebSocketOperation::Open { .. }
        | WebSocketOperation::Cancel => {}
    }
    ControlFlow::Continue(())
}
