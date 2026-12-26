//! Reads a description that the page received from somewhere.

use super::{Codec, Description, Direction, Kind, Section, Setup, Transport};

/// Far above any real description, and small enough to keep a hostile one cheap.
const MAX_BYTES: usize = 1024 * 1024;
const MAX_SECTIONS: usize = 256;

pub(super) fn description(text: &str) -> Result<Description, String> {
    if text.len() > MAX_BYTES {
        return Err("the description is too long".into());
    }
    let mut parser = Parser::default();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        line.split_once('=')
            .filter(|(kind, _)| kind.len() == 1)
            .ok_or("expected <type>=<value>")
            .and_then(|(kind, value)| parser.line(kind, value))
            .map_err(|reason| format!("line {}: {reason}", index + 1))?;
    }
    if !parser.has_version {
        return Err("a description starts with v=0".into());
    }
    finish(&mut parser.result, parser.ended)?;
    Ok(parser.result)
}

#[derive(Default)]
struct Parser {
    result: Description,
    /// What the lines before the first section say for all of them.
    session: Transport,
    direction: Direction,
    ended: bool,
    has_version: bool,
}

impl Parser {
    fn line(&mut self, kind: &str, value: &str) -> Result<(), &'static str> {
        if !self.has_version && kind != "v" {
            return Err("a description starts with v=0");
        }
        match kind {
            "v" if value.trim() == "0" => self.has_version = true,
            "v" => return Err("unknown version"),
            "o" => self.origin(value)?,
            "m" => self.media(value)?,
            "a" => {
                let (name, value) = value.split_once(':').unwrap_or((value, ""));
                self.attribute(name, value).ok_or("bad attribute")?;
            }
            _ => {}
        }
        Ok(())
    }

    fn origin(&mut self, value: &str) -> Result<(), &'static str> {
        let mut fields = value.split_whitespace().skip(1);
        let mut number = || fields.next().and_then(|field| field.parse().ok());
        self.result.session = number().ok_or("bad session number")?;
        self.result.version = number().ok_or("bad session version")?;
        Ok(())
    }

    fn media(&mut self, value: &str) -> Result<(), &'static str> {
        if self.result.sections.len() == MAX_SECTIONS {
            return Err("too many sections");
        }
        let mut section = media_line(value).ok_or("bad media section")?;
        section.transport = self.session.clone();
        section.direction = self.direction;
        self.result.sections.push(section);
        Ok(())
    }

    fn attribute(&mut self, name: &str, value: &str) -> Option<()> {
        if let Some(section) = self.result.sections.last_mut() {
            return section_attribute(section, name, value);
        }
        if name == "group" {
            if let Some(mids) = value.strip_prefix("BUNDLE") {
                self.result.bundle = mids.split_whitespace().map(Into::into).collect();
            }
        } else if name == "end-of-candidates" {
            self.ended = true;
        } else if let Some(direction) = Direction::parse(name) {
            self.direction = direction;
        } else {
            return transport_attribute(&mut self.session, name, value);
        }
        Some(())
    }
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
            transport.fingerprint = fingerprint(value)?;
        }
        "setup" => transport.setup = Some(setup(value)?),
        _ => {}
    }
    Some(())
}

fn fingerprint(value: &str) -> Option<String> {
    let (hash, bytes) = value.split_once(' ')?;
    let valid = bytes
        .split(':')
        .all(|byte| byte.len() == 2 && u8::from_str_radix(byte, 16).is_ok());
    valid.then(|| format!("{} {}", hash.to_ascii_lowercase(), bytes.trim()))
}

fn setup(value: &str) -> Option<Setup> {
    match value {
        "actpass" => Some(Setup::Either),
        "active" => Some(Setup::Active),
        "passive" => Some(Setup::Passive),
        _ => None,
    }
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
    match name {
        "mid" => section.mid = value.trim().into(),
        "rtpmap" | "fmtp" | "rtcp-fb" => codec_attribute(&mut section.codecs, name, value)?,
        "extmap" => section.extensions.push(extension(value)?),
        "msid" => {
            let (stream, track) = value.split_once(' ').unwrap_or((value, ""));
            section.streams.push((stream.into(), track.trim().into()));
        }
        "candidate" => section.candidates.push(format!("candidate:{value}")),
        "end-of-candidates" => section.candidates_complete = true,
        "sctp-port" | "max-message-size" => data_attribute(section, name, value)?,
        "bundle-only" => section.bundle_only = true,
        _ => transport_attribute(&mut section.transport, name, value)?,
    }
    Some(())
}

/// `<payload type> <text>` about one codec, or about all of them for the payload type `*`.
fn codec_attribute(codecs: &mut [Codec], name: &str, value: &str) -> Option<()> {
    let (payload, text) = value.split_once(' ')?;
    let text = text.trim();
    let about = |codec: &&mut Codec| payload == "*" || payload.parse() == Ok(codec.payload);
    for codec in codecs.iter_mut().filter(about) {
        match name {
            "rtpmap" => codec.name = text.into(),
            "fmtp" => codec.parameters = text.into(),
            _ => codec.feedback.push(text.into()),
        }
    }
    Some(())
}

fn data_attribute(section: &mut Section, name: &str, value: &str) -> Option<()> {
    let value = value.trim();
    if name == "sctp-port" {
        section.sctp_port = Some(value.parse().ok()?);
    } else {
        section.max_message_size = Some(value.parse().ok()?);
    }
    Some(())
}

fn extension(value: &str) -> Option<(u8, String)> {
    let (id, uri) = value.split_once(' ')?;
    let id = id.split('/').next()?.parse().ok()?;
    let uri = uri.split_whitespace().next()?;
    Some((id, uri.into()))
}
