//! Unpacks a WOFF container into the SFNT font it holds.
//! https://www.w3.org/TR/WOFF/
use super::{read_u16, read_u32, write_u16, write_u32};
use crate::limits::{MAX_FONT_BYTES, MAX_FONT_TABLES};
use flate2::read::ZlibDecoder;
use std::io::Read;

struct Header {
    declared_length: usize,
    table_count: usize,
    total_sfnt_size: usize,
}

#[derive(Clone, Copy)]
struct WoffTable {
    tag: [u8; 4],
    source_offset: usize,
    compressed_length: usize,
    original_length: usize,
    checksum: u32,
}

pub(super) fn decode_woff(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let header = Header::read(bytes)?;
    let tables = (0..header.table_count)
        .map(|index| WoffTable::read(bytes, index, header.declared_length))
        .collect::<Result<Vec<_>, _>>()?;

    let directory_size = 12 + header.table_count * 16;
    if header.total_sfnt_size < directory_size {
        return Err("invalid WOFF SFNT size".into());
    }
    let mut output = vec![0_u8; header.total_sfnt_size];
    output[..4].copy_from_slice(&bytes[4..8]);
    write_search_header(&mut output, header.table_count)?;

    let mut destination = directory_size;
    let mut head_offset = None;
    for (index, table) in tables.iter().enumerate() {
        destination = align4(destination);
        let end = destination
            .checked_add(table.original_length)
            .filter(|end| *end <= output.len())
            .ok_or_else(|| "WOFF tables exceed declared SFNT size".to_string())?;
        table.unpack(bytes, &mut output[destination..end])?;
        table.write_record(&mut output, 12 + index * 16, destination)?;
        if &table.tag == b"head" && table.original_length >= 12 {
            head_offset = Some(destination);
        }
        destination = end;
    }
    if let Some(head) = head_offset {
        write_checksum_adjustment(&mut output, head)?;
    }
    Ok(output)
}

impl Header {
    fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 44 || bytes.get(..4) != Some(b"wOFF") {
            return Err("invalid WOFF header".into());
        }
        let header = Self {
            declared_length: read_u32(bytes, 8)? as usize,
            table_count: read_u16(bytes, 12)? as usize,
            total_sfnt_size: read_u32(bytes, 16)? as usize,
        };
        if header.declared_length > bytes.len()
            || header.table_count == 0
            || header.table_count > MAX_FONT_TABLES
            || header.total_sfnt_size > MAX_FONT_BYTES
            || 44 + header.table_count * 20 > header.declared_length
        {
            return Err("WOFF header exceeds resource limits".into());
        }
        Ok(header)
    }
}

impl WoffTable {
    fn read(bytes: &[u8], index: usize, declared_length: usize) -> Result<Self, String> {
        let record = 44 + index * 20;
        let source_offset = read_u32(bytes, record + 4)? as usize;
        let compressed_length = read_u32(bytes, record + 8)? as usize;
        let original_length = read_u32(bytes, record + 12)? as usize;
        if source_offset
            .checked_add(compressed_length)
            .is_none_or(|end| end > declared_length)
            || compressed_length > original_length
        {
            return Err("invalid WOFF table bounds".into());
        }
        Ok(Self {
            tag: bytes[record..record + 4].try_into().unwrap(),
            source_offset,
            compressed_length,
            original_length,
            checksum: read_u32(bytes, record + 16)?,
        })
    }

    /// Writes the table's contents, inflated if they are compressed, to `output`.
    fn unpack(&self, bytes: &[u8], output: &mut [u8]) -> Result<(), String> {
        let source = &bytes[self.source_offset..self.source_offset + self.compressed_length];
        if self.compressed_length == self.original_length {
            output.copy_from_slice(source);
            return Ok(());
        }
        let decoder = ZlibDecoder::new(source);
        let mut decoded = Vec::with_capacity(self.original_length);
        decoder
            // The declaration is not proof of the inflated length. Stop
            // after one excess byte instead of allocating an unbounded
            // decompression bomb before noticing the length mismatch.
            .take(self.original_length as u64 + 1)
            .read_to_end(&mut decoded)
            .map_err(|error| format!("decompress WOFF table: {error}"))?;
        if decoded.len() != self.original_length {
            return Err("decompressed WOFF table has the wrong length".into());
        }
        output.copy_from_slice(&decoded);
        Ok(())
    }

    fn write_record(
        &self,
        output: &mut [u8],
        record: usize,
        destination: usize,
    ) -> Result<(), String> {
        output[record..record + 4].copy_from_slice(&self.tag);
        write_u32(output, record + 4, self.checksum)?;
        write_u32(output, record + 8, destination as u32)?;
        write_u32(output, record + 12, self.original_length as u32)
    }
}

/// The table count and the binary-search fields derived from it.
fn write_search_header(output: &mut [u8], table_count: usize) -> Result<(), String> {
    write_u16(output, 4, table_count as u16)?;
    let maximum_power = (usize::BITS - 1 - table_count.leading_zeros()) as u16;
    let search_range = (1_u16 << maximum_power) * 16;
    write_u16(output, 6, search_range)?;
    write_u16(output, 8, maximum_power)?;
    write_u16(output, 10, table_count as u16 * 16 - search_range)
}

/// Sets `checkSumAdjustment` of the `head` table from the checksum of the whole font.
fn write_checksum_adjustment(output: &mut [u8], head: usize) -> Result<(), String> {
    output[head + 8..head + 12].fill(0);
    let checksum = output.chunks(4).fold(0_u32, |sum, chunk| {
        let mut word = [0_u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    });
    write_u32(output, head + 8, 0xB1B0_AFBA_u32.wrapping_sub(checksum))
}

pub(super) fn align4(value: usize) -> usize {
    (value + 3) & !3
}
