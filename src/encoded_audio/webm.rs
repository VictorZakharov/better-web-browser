//! Complete bounded EBML envelope policy, not a Matroska demuxer. Symphonia
//! interprets timing, block lacing and packets after this allocation preflight.

use super::Budget;
#[path = "webm_checksum.rs"]
mod checksum;
#[path = "webm_policy.rs"]
mod policy;
#[path = "webm_timing.rs"]
mod timing;
use policy::{Policy, Scope};

const HEADER: u32 = 0x1a45_dfa3;
const SEGMENT: u32 = 0x1853_8067;
const CLUSTER: u32 = 0x1f43_b675;
const TRACKS: u32 = 0x1654_ae6b;
const TRACK: u32 = 0xae;
const CRC32: u32 = 0xbf;
const MAX_LEAF: usize = 256 * 1024;

pub(super) fn validate(bytes: &[u8], budget: &mut Budget<'_>) -> Result<(), String> {
    validate_profile(bytes, budget, false)
}

pub(crate) fn validate_profile(
    bytes: &[u8],
    budget: &mut Budget<'_>,
    opus: bool,
) -> Result<(), String> {
    if !bytes.starts_with(&HEADER.to_be_bytes()) {
        return Err("WebM EBML header is missing".into());
    }
    let mut policy = Policy {
        opus,
        ..Policy::default()
    };
    walk(bytes, 0, 0, budget, &mut policy)?;
    if policy.headers != 1
        || !policy.webm
        || policy.segments != 1
        || policy.tracks != 1
        || policy.blocks == 0
    {
        return Err("WebM requires one complete document with one admitted audio track".into());
    }
    policy.timing.validate()?;
    Ok(())
}

struct Element<'a> {
    id: u32,
    payload: &'a [u8],
    unknown_size: bool,
    /// Offset of the next element.
    end: usize,
}

fn walk(
    mut bytes: &[u8],
    parent: u32,
    depth: usize,
    budget: &mut Budget<'_>,
    policy: &mut Policy,
) -> Result<(), String> {
    if depth > 12 {
        return Err("WebM metadata nesting exceeds admission limit".into());
    }
    let mut scope = Scope::new(parent);
    let original_len = bytes.len();
    while !bytes.is_empty() {
        let element = read_element(bytes, budget)?;
        policy
            .timing
            .metadata(element.id, parent, element.payload)?;
        let rest = &bytes[element.end..];
        if element.id == CRC32 {
            let first = parent != 0 && bytes.len() == original_len;
            checksum::validate(first, element.payload, rest, budget)?;
        } else {
            policy.admit(&element, &mut scope)?;
        }
        if master(element.id) {
            walk(element.payload, element.id, depth + 1, budget, policy)?;
        }
        bytes = rest;
    }
    scope.finish()
}

fn read_element<'a>(bytes: &'a [u8], budget: &mut Budget<'_>) -> Result<Element<'a>, String> {
    budget.step()?;
    let (id, id_bytes) = vint(bytes, true)?;
    let id = u32::try_from(id).map_err(|_| "WebM element ID is too wide")?;
    let (size, size_bytes) = vint(&bytes[id_bytes..], false)?;
    let header_bytes = id_bytes + size_bytes;
    let unknown = size == (1_u64 << (7 * size_bytes)) - 1;
    if unknown && id != SEGMENT && id != CLUSTER {
        return Err("WebM unknown size is permitted only for Segment and Cluster".into());
    }
    let payload_bytes = if unknown && id == CLUSTER {
        unknown_cluster_length(&bytes[header_bytes..], budget)?
    } else if unknown {
        bytes.len() - header_bytes
    } else {
        usize::try_from(size).map_err(|_| "WebM element length exceeds address space")?
    };
    let end = header_bytes
        .checked_add(payload_bytes)
        .filter(|end| *end <= bytes.len())
        .ok_or("WebM element payload is truncated")?;
    let payload = &bytes[header_bytes..end];
    if !master(id) && id != 0xec && payload.len() > MAX_LEAF {
        return Err("WebM metadata or packet exceeds admission allocation limit".into());
    }
    Ok(Element {
        id,
        payload,
        unknown_size: unknown,
        end,
    })
}

pub(crate) fn unknown_cluster_length(
    bytes: &[u8],
    budget: &mut Budget<'_>,
) -> Result<usize, String> {
    // An unknown-sized Cluster ends at the next Segment-level element, not
    // necessarily at EOF. Do not recursively nest following live clusters.
    let mut offset = 0_usize;
    while offset < bytes.len() {
        budget.step()?;
        let (id, width) = vint(&bytes[offset..], true)?;
        if matches!(
            id,
            0x114d_9b74
                | 0x1549_a966
                | 0x1654_ae6b
                | 0x1f43_b675
                | 0x1c53_bb6b
                | 0x1941_a469
                | 0x1043_a770
                | 0x1254_c367
        ) {
            return Ok(offset);
        }
        let (size, size_width) = vint(&bytes[offset + width..], false)?;
        if size == (1_u64 << (7 * size_width)) - 1 {
            return Err("WebM Cluster child requires a bounded finite size".into());
        }
        offset = offset
            .checked_add(width + size_width)
            .and_then(|start| {
                usize::try_from(size)
                    .ok()
                    .and_then(|size| start.checked_add(size))
            })
            .filter(|end| *end <= bytes.len())
            .ok_or("WebM Cluster child is truncated")?;
    }
    Ok(offset)
}

pub(crate) fn vint(bytes: &[u8], id: bool) -> Result<(u64, usize), String> {
    let first = *bytes.first().ok_or("WebM variable integer is truncated")?;
    let width = first.leading_zeros() as usize + 1;
    if width > if id { 4 } else { 8 } {
        return Err("WebM variable integer width is invalid".into());
    }
    let bytes = bytes
        .get(..width)
        .ok_or("WebM variable integer is truncated")?;
    let mut value = u64::from(if id {
        first
    } else {
        first & ((0xff_u16 >> width) as u8)
    });
    for byte in &bytes[1..] {
        value = (value << 8) | u64::from(*byte);
    }
    Ok((value, width))
}

pub(crate) fn uint(bytes: &[u8]) -> Result<u64, String> {
    if bytes.is_empty() || bytes.len() > 8 {
        return Err("WebM unsigned metadata width is invalid".into());
    }
    Ok(bytes
        .iter()
        .fold(0, |value, byte| (value << 8) | u64::from(*byte)))
}

fn require_uint(bytes: &[u8], expected: u64, name: &str) -> Result<(), String> {
    if uint(bytes)? != expected {
        return Err(format!("{name} is unsupported"));
    }
    Ok(())
}

fn master(id: u32) -> bool {
    // Traverse supported EBML master envelopes even when their metadata is
    // irrelevant to audio, so nested claimed binary sizes cannot bypass bounds.
    matches!(
        id,
        HEADER
            | SEGMENT
            | CLUSTER
            | TRACKS
            | TRACK
            | 0xe1
            | 0xa0
            | 0x1549_a966
            | 0x114d_9b74
            | 0x4dbb
            | 0x1c53_bb6b
            | 0xbb
            | 0xb7
            | 0x1254_c367
            | 0x7373
            | 0x63c0
            | 0x67c8
            | 0x1043_a770
            | 0x45b9
            | 0xb6
            | 0x80
            | 0x1941_a469
            | 0x61a7
            | 0x4281
            | 0x6944
            | 0x6911
            | 0x8f
            | 0x4520
            | 0x75a1
            | 0xa6
            | 0xc8
            | 0x8e
            | 0xe8
            | 0x5854
            | 0xdb
            | 0x6924
            | 0x41e4
            | 0x6624
    )
}

#[cfg(test)]
#[path = "webm_tests.rs"]
mod tests;
#[cfg(test)]
pub(super) use tests::overflowing_second_cluster;
