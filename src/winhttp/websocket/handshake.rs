//! The opening handshake and the checks around it.

use super::*;

/// Checks the server's answer and returns the subprotocol it selected, if any.
pub(super) fn accepted_protocol(
    request: &InternetHandle,
    protocols: &[String],
) -> Result<String, String> {
    if query_status(request.0)? != 101 {
        return Err("WebSocket server did not accept the opening handshake".into());
    }
    let protocol = selected_protocol(&query_raw_headers(request.0)?)?;
    if !protocol.is_empty() && !protocols.contains(&protocol) {
        return Err("WebSocket server selected an unoffered subprotocol".into());
    }
    Ok(protocol)
}

pub(super) fn valid_protocols(protocols: &[String]) -> bool {
    protocols.len() <= 32
        && protocols.iter().all(|protocol| valid_protocol(protocol))
        && !protocols
            .iter()
            .enumerate()
            .any(|(index, protocol)| protocols[..index].iter().any(|earlier| earlier == protocol))
}

pub(super) fn check_client(
    url: &SocketUrl,
    document_url: &str,
    origin: &str,
    policy: &PolicyContainer,
) -> Result<(), String> {
    let document = url::Url::parse(document_url).map_err(|_| "Invalid document origin")?;
    if !matches!(document.scheme(), "http" | "https") {
        return Err("WebSocket requires a network document origin".into());
    }
    if document.scheme() == "https" && url.transport.scheme != "https" {
        return Err("Mixed-content WebSocket was blocked".into());
    }
    if !policy.allows_url("connect-src", &url.public, 0) {
        return Err("Content Security Policy blocked the WebSocket connection".into());
    }
    if origin != "null" && origin != document.origin().ascii_serialization() {
        return Err("WebSocket client origin does not match its document".into());
    }
    Ok(())
}

pub(super) fn open_upgrade_request(
    connection: &InternetHandle,
    transport: &ParsedUrl,
) -> Result<InternetHandle, String> {
    let verb = wide("GET");
    let object = wide(&transport.path_and_query);
    let secure = transport.scheme == "https";
    let request = InternetHandle::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            verb.as_ptr(),
            object.as_ptr(),
            null(),
            null(),
            null(),
            if secure { WINHTTP_FLAG_SECURE } else { 0 },
        )
    })?;
    configure_request(request.0).map_err(|error| error.to_string())?;
    check(
        unsafe {
            WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET,
                null_mut(),
                0,
            )
        },
        "enable WebSocket upgrade",
    )?;
    Ok(request)
}

pub(super) fn send_handshake(request: &InternetHandle, headers: &str) -> Result<(), String> {
    let headers = wide(headers);
    check(
        unsafe {
            WinHttpSendRequest(
                request.0,
                headers.as_ptr(),
                (headers.len() - 1) as u32,
                null_mut(),
                0,
                0,
                0,
            )
        },
        "send WebSocket opening handshake",
    )?;
    check(
        unsafe { WinHttpReceiveResponse(request.0, null_mut()) },
        "receive WebSocket opening handshake",
    )?;
    Ok(())
}
