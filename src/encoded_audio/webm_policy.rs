//! Which elements an admitted WebM document may hold, and where.

use super::*;

#[derive(Default)]
pub(super) struct Policy {
    pub(super) opus: bool,
    pub(super) headers: usize,
    pub(super) webm: bool,
    pub(super) segments: usize,
    pub(super) tracks: usize,
    pub(super) blocks: usize,
    pub(super) timing: timing::Timing,
}

/// What one master element has shown about its children so far.
pub(super) struct Scope {
    pub(super) parent: u32,
    pub(super) audio_type: bool,
    pub(super) codec: bool,
    pub(super) private: bool,
    pub(super) timestamp: bool,
}

impl Policy {
    pub(super) fn admit(&mut self, element: &Element<'_>, scope: &mut Scope) -> Result<(), String> {
        let (id, parent, payload) = (element.id, scope.parent, element.payload);
        match id {
            HEADER => self.header(parent, element.unknown_size),
            SEGMENT => self.segment(parent),
            CLUSTER if parent != SEGMENT => Err("WebM Cluster is outside Segment".into()),
            TRACK => self.track(parent),
            0xe7 if parent == CLUSTER => scope.timestamp(payload),
            0xa0 if parent != CLUSTER || !scope.timestamp => {
                Err("WebM BlockGroup is outside a timestamped Cluster".into())
            }
            0xe0 | 0x6d80 | 0xe2 => {
                Err("WebM video and encoded/encrypted/composite tracks are unsupported".into())
            }
            0xa3 | 0xa1 => self.block(id, scope, payload),
            _ if parent == HEADER => self.header_field(id, payload),
            _ if parent == TRACK => scope.track_field(id, payload, self.opus),
            _ if parent == 0 && id != 0xec => {
                Err("WebM has trailing or unsupported top-level elements".into())
            }
            _ => Ok(()),
        }
    }

    fn header(&mut self, parent: u32, unknown_size: bool) -> Result<(), String> {
        if parent != 0 || self.headers != 0 || self.segments != 0 || unknown_size {
            return Err("WebM EBML header is misplaced or repeated".into());
        }
        self.headers += 1;
        Ok(())
    }

    fn segment(&mut self, parent: u32) -> Result<(), String> {
        if parent != 0 || self.headers != 1 || self.segments != 0 {
            return Err("WebM Segment is misplaced or repeated".into());
        }
        self.segments += 1;
        Ok(())
    }

    fn header_field(&mut self, id: u32, payload: &[u8]) -> Result<(), String> {
        match id {
            0x4282 => {
                if self.webm || payload != b"webm" {
                    return Err("EBML DocType is not WebM".into());
                }
                self.webm = true;
                Ok(())
            }
            0x42f7 => require_uint(payload, 1, "EBML read version"),
            0x42f2 => require_uint(payload, 4, "EBML maximum ID width"),
            0x42f3 if !(1..=8).contains(&uint(payload)?) => {
                Err("EBML maximum size width is unsupported".into())
            }
            0x4285 if !(1..=2).contains(&uint(payload)?) => {
                Err("WebM read version is unsupported".into())
            }
            _ => Ok(()),
        }
    }

    fn track(&mut self, parent: u32) -> Result<(), String> {
        if parent != TRACKS || self.tracks != 0 {
            return Err("WebM requires one audio track".into());
        }
        self.tracks += 1;
        Ok(())
    }

    fn block(&mut self, id: u32, scope: &Scope, payload: &[u8]) -> Result<(), String> {
        let placed = match id {
            0xa3 => scope.parent == CLUSTER && scope.timestamp,
            _ => scope.parent == 0xa0,
        };
        if !placed {
            return Err("WebM block is outside its timestamped Cluster or BlockGroup".into());
        }
        if payload.is_empty() {
            return Err("WebM block is empty".into());
        }
        self.timing.block(payload)?;
        self.blocks += 1;
        Ok(())
    }
}

impl Scope {
    pub(super) fn new(parent: u32) -> Self {
        Self {
            parent,
            audio_type: false,
            codec: false,
            private: false,
            timestamp: false,
        }
    }

    fn timestamp(&mut self, payload: &[u8]) -> Result<(), String> {
        if self.timestamp {
            return Err("WebM Cluster repeats its Timestamp".into());
        }
        uint(payload)?;
        self.timestamp = true;
        Ok(())
    }

    fn track_field(&mut self, id: u32, payload: &[u8], opus: bool) -> Result<(), String> {
        match id {
            0x83 => {
                if self.audio_type || uint(payload)? != 2 {
                    return Err("WebM video or non-audio track is unsupported".into());
                }
                self.audio_type = true;
            }
            0x86 => {
                let expected: &[u8] = if opus { b"A_OPUS" } else { b"A_VORBIS" };
                if self.codec || payload != expected {
                    return Err("WebM audio codec does not match the admitted profile".into());
                }
                self.codec = true;
            }
            0x63a2 => self.codec_private(payload, opus)?,
            _ => {}
        }
        Ok(())
    }

    fn codec_private(&mut self, payload: &[u8], opus: bool) -> Result<(), String> {
        if self.private {
            return Err("WebM repeats CodecPrivate".into());
        }
        if opus {
            crate::webm_opus::header::read(payload)?;
        } else {
            crate::ogg_vorbis_headers::preflight_xiph_laced(payload, 8)?;
        }
        self.private = true;
        Ok(())
    }

    pub(super) fn finish(&self) -> Result<(), String> {
        if self.parent == TRACK && (!self.audio_type || !self.codec || !self.private) {
            return Err("WebM audio track headers are incomplete".into());
        }
        if self.parent == CLUSTER && !self.timestamp {
            return Err("WebM Cluster has no Timestamp".into());
        }
        Ok(())
    }
}
