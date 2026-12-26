//! Writes the description of Breeze's own side.

use super::{Codec, Description, Kind, Section, Setup, Transport};
use std::fmt::{self, Display, Formatter};

impl Display for Description {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "v=0\r\no=- {} {} IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n",
            self.session, self.version
        )?;
        if !self.bundle.is_empty() {
            write!(out, "a=group:BUNDLE {}\r\n", self.bundle.join(" "))?;
        }
        out.write_str("a=extmap-allow-mixed\r\na=msid-semantic: WMS *\r\n")?;
        for section in &self.sections {
            section.fmt(out)?;
        }
        Ok(())
    }
}

impl Display for Section {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "m={} {} {} {}\r\nc=IN IP4 0.0.0.0\r\n",
            self.kind.name(),
            self.port,
            self.protocol,
            self.formats.join(" ")
        )?;
        for candidate in &self.candidates {
            write!(out, "a={candidate}\r\n")?;
        }
        if self.candidates_complete {
            out.write_str("a=end-of-candidates\r\n")?;
        }
        write_transport(out, &self.transport)?;
        write!(out, "a=mid:{}\r\n", self.mid)?;
        if self.bundle_only {
            out.write_str("a=bundle-only\r\n")?;
        }
        if self.kind == Kind::Application {
            self.write_data(out)
        } else {
            self.write_media(out)
        }
    }
}

impl Section {
    fn write_data(&self, out: &mut Formatter<'_>) -> fmt::Result {
        if let Some(port) = self.sctp_port {
            write!(out, "a=sctp-port:{port}\r\n")?;
        }
        if let Some(size) = self.max_message_size {
            write!(out, "a=max-message-size:{size}\r\n")?;
        }
        Ok(())
    }

    fn write_media(&self, out: &mut Formatter<'_>) -> fmt::Result {
        for (id, uri) in &self.extensions {
            write!(out, "a=extmap:{id} {uri}\r\n")?;
        }
        write!(out, "a={}\r\n", self.direction)?;
        for (stream, track) in &self.streams {
            write!(out, "a=msid:{stream} {track}\r\n")?;
        }
        out.write_str("a=rtcp-mux\r\na=rtcp-rsize\r\n")?;
        for codec in &self.codecs {
            write_codec(out, codec)?;
        }
        Ok(())
    }
}

fn write_codec(out: &mut Formatter<'_>, codec: &Codec) -> fmt::Result {
    write!(out, "a=rtpmap:{} {}\r\n", codec.payload, codec.name)?;
    for feedback in &codec.feedback {
        write!(out, "a=rtcp-fb:{} {feedback}\r\n", codec.payload)?;
    }
    if !codec.parameters.is_empty() {
        write!(out, "a=fmtp:{} {}\r\n", codec.payload, codec.parameters)?;
    }
    Ok(())
}

fn write_transport(out: &mut Formatter<'_>, transport: &Transport) -> fmt::Result {
    if !transport.ice_user.is_empty() {
        write!(
            out,
            "a=ice-ufrag:{}\r\na=ice-pwd:{}\r\na=ice-options:trickle\r\na=fingerprint:{}\r\n",
            transport.ice_user, transport.ice_password, transport.fingerprint
        )?;
    }
    if let Some(setup) = transport.setup {
        let setup = match setup {
            Setup::Either => "actpass",
            Setup::Active => "active",
            Setup::Passive => "passive",
        };
        write!(out, "a=setup:{setup}\r\n")?;
    }
    Ok(())
}
