//! Reads a description that the page received from somewhere.

use super::{Codec, Description, Direction, Kind, Section, Setup, Transport};

/// Far above any real description, and small enough to keep a hostile one cheap.
const MAX_BYTES: usize = 1024 * 1024;
const MAX_SECTIONS: usize = 256;

pub(super) fn description(text: &str) -> Result<Description, String> {
    if text.len() > MAX_BYTES {
        return Err("the description is too long".into());
    }
    let mut result = Description::default();
    let mut session = Transport::default();
    let mut session_direction = Direction::default();
    let mut ended = false;
    let mut has_version = false;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let fail = |reason: &str| format!("line {}: {reason}", index + 1);
        let (kind, value) = line
            .split_once('=')
            .filter(|(kind, _)| kind.len() == 1)
            .ok_or_else(|| fail("expected <type>=<value>"))?;
        if !has_version && kind != "v" {
            return Err(fail("a description starts with v=0"));
        }
        match kind {
            "v" if value.trim() == "0" => has_version = true,
            "v" => return Err(fail("unknown version")),
            "o" => {
                let mut fields = value.split_whitespace().skip(1);
                let mut number = || fields.next().and_then(|field| field.parse().ok());
                result.session = number().ok_or_else(|| fail("bad session number"))?;
                result.version = number().ok_or_else(|| fail("bad session version"))?;
            }
            "m" => {
                if result.sections.len() == MAX_SECTIONS {
                    return Err(fail("too many sections"));
                }
                let mut section = media_line(value).ok_or_else(|| fail("bad media section"))?;
                section.transport = session.clone();
                section.direction = session_direction;
                result.sections.push(section);
            }
            "a" => {
                let (name, value) = value.split_once(':').unwrap_or((value, ""));
                match result.sections.last_mut() {
                    Some(section) => section_attribute(section, name, value),
                    None if name == "group" => {
                        if let Some(mids) = value.strip_prefix("BUNDLE") {
                            result.bundle = mids.split_whitespace().map(Into::into).collect();
                        }
                        Some(())
                    }
                    None if name == "end-of-candidates" => {
                        ended = true;
                        Some(())
                    }
                    None => match Direction::parse(name) {
                        Some(direction) => {
                            session_direction = direction;
                            Some(())
                        }
                        None => transport_attribute(&mut session, name, value),
                    },
                }
                .ok_or_else(|| fail("bad attribute"))?;
            }
            _ => {}
        }
    }
    if !has_version {
        return Err("a description starts with v=0".into());
    }
    finish(&mut result, ended)?;
    Ok(result)
}

fn finish(result: &mut Description, ended: bool) -> Result<(), String> {
    for (index, section) in result.sections.iter_mut().enumerate() {
        // Descriptions from before `a=mid` have none. JSEP numbers them.
        if section.mid.is_empty() {
            section.mid = index.to_string();
        }
        section.candidates_complete |= ended;
    }
    let mut mids: Vec<_> = result.sections.iter().map(|section| &section.mid).collect();
    mids.sort_unstable();
    if mids.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("two sections have the same a=mid".into());
    }
    if let Some(mid) = result
        .bundle
        .iter()
        .find(|mid| result.section(mid).is_none())
    {
        return Err(format!("the BUNDLE group names an unknown section {mid}"));
    }
    // Everything runs over the first section's transport, so the others may leave theirs out.
    if let Some(shared) = result.transport().cloned() {
        for section in &mut result.sections {
            if section.transport.ice_user.is_empty() {
                section.transport = shared.clone();
            }
        }
    }
    Ok(())
}

fn media_line(value: &str) -> Option<Section> {
    let mut fields = value.split_whitespace();
    let mut section = Section::new(Kind::parse(fields.next()?), String::new());
    section.port = fields.next()?.split('/').next()?.parse().ok()?;
    section.protocol = fields.next()?.into();
    section.formats = fields.map(Into::into).collect();
    if section.formats.is_empty() {
        return None;
    }
    if section.kind.is_media() {
        section.codecs = section
            .formats
            .iter()
            .filter_map(|format| format.parse().ok())
            .map(|payload| Codec {
                payload,
                // The only static payload types that WebRTC knows.
                name: match payload {
                    0 => "PCMU/8000".into(),
                    8 => "PCMA/8000".into(),
                    _ => String::new(),
                },
                parameters: String::new(),
                feedback: Vec::new(),
            })
            .collect();
    }
    Some(section)
}

fn transport_attribute(transport: &mut Transport, name: &str, value: &str) -> Option<()> {
    match name {
        // https://www.rfc-editor.org/rfc/rfc8839#section-5.4
        "ice-ufrag" => transport.ice_user = ice_text(value, 4)?,
        "ice-pwd" => transport.ice_password = ice_text(value, 22)?,
        // Of several fingerprints the strongest counts, and everybody sends SHA-256.
        "fingerprint"
            if !transport
                .fingerprint
                .to_ascii_lowercase()
                .starts_with("sha-256 ") =>
        {
            let (hash, bytes) = value.split_once(' ')?;
            let valid = bytes
                .split(':')
                .all(|byte| byte.len() == 2 && u8::from_str_radix(byte, 16).is_ok());
            if !valid {
                return None;
            }
            transport.fingerprint = format!("{} {}", hash.to_ascii_lowercase(), bytes.trim());
        }
        "setup" => {
            transport.setup = Some(match value {
                "actpass" => Setup::Either,
                "active" => Setup::Active,
                "passive" => Setup::Passive,
                _ => return None,
            });
        }
        _ => {}
    }
    Some(())
}

fn ice_text(value: &str, shortest: usize) -> Option<String> {
    let valid = (shortest..=256).contains(&value.len())
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'-' | b'_' | b'=')
        });
    valid.then(|| value.into())
}

fn section_attribute(section: &mut Section, name: &str, value: &str) -> Option<()> {
    if let Some(direction) = Direction::parse(name) {
        section.direction = direction;
        return Some(());
    }
    let codec = |section: &mut Section, value: &str| -> Option<(Vec<usize>, String)> {
        let (payload, rest) = value.split_once(' ')?;
        let matching = section
            .codecs
            .iter()
            .enumerate()
            .filter(|(_, codec)| payload == "*" || payload.parse() == Ok(codec.payload))
            .map(|(index, _)| index)
            .collect();
        Some((matching, rest.trim().into()))
    };
    match name {
        "mid" => section.mid = value.trim().into(),
        "rtpmap" => {
            let (matching, name) = codec(section, value)?;
            for index in matching {
                section.codecs[index].name.clone_from(&name);
            }
        }
        "fmtp" => {
            let (matching, parameters) = codec(section, value)?;
            for index in matching {
                section.codecs[index].parameters.clone_from(&parameters);
            }
        }
        "rtcp-fb" => {
            let (matching, feedback) = codec(section, value)?;
            for index in matching {
                section.codecs[index].feedback.push(feedback.clone());
            }
        }
        "extmap" => {
            let (id, uri) = value.split_once(' ')?;
            let id = id.split('/').next()?.parse().ok()?;
            let uri = uri.split_whitespace().next()?;
            section.extensions.push((id, uri.into()));
        }
        "msid" => {
            let (stream, track) = value.split_once(' ').unwrap_or((value, ""));
            section.streams.push((stream.into(), track.trim().into()));
        }
        "candidate" => section.candidates.push(format!("candidate:{value}")),
        "end-of-candidates" => section.candidates_complete = true,
        "sctp-port" => section.sctp_port = Some(value.trim().parse().ok()?),
        "max-message-size" => section.max_message_size = Some(value.trim().parse().ok()?),
        "bundle-only" => section.bundle_only = true,
        _ => transport_attribute(&mut section.transport, name, value)?,
    }
    Some(())
}
