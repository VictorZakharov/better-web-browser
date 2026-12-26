//! Bounded physical Ogg policy, not a replacement for the upstream demuxer.
//! Check complete framing and allocation bounds before PacketReader reassembly.

use ogg::reading::PageParser;

pub(crate) struct Page {
    pub(crate) granule: u64,
    pub(crate) segments: usize,
    pub(crate) completed_packets: usize,
    pub(crate) continued: bool,
    pub(crate) eos: bool,
}

pub(crate) struct Envelope {
    pub(crate) serial: u32,
    pub(crate) pages: Vec<Page>,
}

pub(crate) fn inspect(
    bytes: &[u8],
    packet_limit: impl Fn(usize) -> usize,
    mut step: impl FnMut() -> Result<(), String>,
) -> Result<Envelope, String> {
    let mut remaining = bytes;
    let mut framing = Framing::default();
    let mut pages = Vec::new();
    while !remaining.is_empty() {
        step()?;
        let (page, end) = framing.read_page(remaining, &packet_limit)?;
        pages.push(page);
        remaining = &remaining[end..];
    }
    if !framing.ended || pages.len() < 3 {
        return Err("Ogg source has no complete EOS audio page".into());
    }
    Ok(Envelope {
        serial: framing.serial.ok_or("Ogg source has no pages")?,
        pages,
    })
}

/// What the pages so far say about the next one.
#[derive(Default)]
struct Framing {
    serial: Option<u32>,
    sequence: u32,
    continued: bool,
    packet_bytes: usize,
    packet_index: usize,
    ended: bool,
}

impl Framing {
    /// Checks the first page of `remaining` and returns it with its length.
    fn read_page(
        &mut self,
        remaining: &[u8],
        packet_limit: impl Fn(usize) -> usize,
    ) -> Result<(Page, usize), String> {
        let header: [u8; 27] = remaining
            .get(..27)
            .and_then(|head| head.try_into().ok())
            .ok_or("Ogg page header is truncated")?;
        self.admit_header(&header)?;
        let (mut parser, segments) =
            PageParser::new(header).map_err(|error| format!("read Ogg page: {error}"))?;
        let laces = remaining
            .get(27..27 + segments)
            .ok_or("Ogg page segment table is truncated")?;
        let completed_packets = self.add_segments(laces, packet_limit)?;
        let body_bytes = parser.parse_segments(laces.to_vec());
        let end = 27 + segments + body_bytes;
        let body = remaining
            .get(27 + segments..end)
            .ok_or("Ogg page body is truncated")?;
        parser
            .parse_packet_data(body.to_vec())
            .map_err(|error| format!("verify Ogg page: {error}"))?;
        self.ended = header[5] & 4 != 0;
        if self.ended && self.continued {
            return Err("Ogg EOS leaves an incomplete packet".into());
        }
        let page = Page {
            granule: u64::from_le_bytes(header[6..14].try_into().unwrap()),
            segments,
            completed_packets,
            continued: self.continued,
            eos: self.ended,
        };
        Ok((page, end))
    }

    fn admit_header(&mut self, header: &[u8; 27]) -> Result<(), String> {
        let serial = u32::from_le_bytes(header[14..18].try_into().unwrap());
        let sequence = u32::from_le_bytes(header[18..22].try_into().unwrap());
        let flags = header[5];
        if header[..4] != *b"OggS"
            || flags & !7 != 0
            || self.ended
            || sequence != self.sequence
            || self.serial.is_some_and(|value| value != serial)
            || (flags & 1 != 0) != self.continued
            || (flags & 2 != 0) != self.serial.is_none()
        {
            return Err("Ogg requires consecutive pages of one complete logical stream".into());
        }
        self.serial = Some(serial);
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("Ogg page sequence overflows admission limit")?;
        Ok(())
    }

    /// Adds a page's segments to the current packet and returns how many packets they end.
    fn add_segments(
        &mut self,
        laces: &[u8],
        packet_limit: impl Fn(usize) -> usize,
    ) -> Result<usize, String> {
        let mut completed_packets = 0;
        for lace in laces {
            self.packet_bytes = self
                .packet_bytes
                .checked_add(usize::from(*lace))
                .ok_or("Ogg packet size overflows admission limit")?;
            if self.packet_bytes > packet_limit(self.packet_index) {
                return Err("Ogg packet exceeds admission allocation limit".into());
            }
            self.continued = *lace == 255;
            if !self.continued {
                self.packet_bytes = 0;
                self.packet_index = self
                    .packet_index
                    .checked_add(1)
                    .ok_or("Ogg packet count overflows admission limit")?;
                completed_packets += 1;
            }
        }
        Ok(completed_packets)
    }
}
