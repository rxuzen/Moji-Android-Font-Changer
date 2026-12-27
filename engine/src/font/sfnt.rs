use anyhow::{bail, Result};
use std::collections::BTreeMap;

/// Pure-Rust SFNT (TTF/OTF) container editor with exact OpenType checksum calculation.
#[derive(Debug, Clone)]
pub struct SfntFont {
    pub sfnt_version: u32,
    pub tables: BTreeMap<[u8; 4], Vec<u8>>,
}

impl SfntFont {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 12 {
            bail!("SFNT data too short ({} bytes)", data.len());
        }
        let sfnt_version = read_u32(data, 0)?;
        match sfnt_version {
            0x0001_0000 | 0x4F54_544F | 0x7472_7565 | 0x7479_7031 => {} // TTF, OTTO, true, typ1
            0x7474_6366 => bail!("Input is a TTC collection; extract an individual face first"),
            other => bail!("Unsupported SFNT signature: 0x{other:08X}"),
        }
        let num_tables = read_u16(data, 4)? as usize;
        let dir_end = 12usize
            .checked_add(num_tables.checked_mul(16).ok_or_else(|| anyhow::anyhow!("Table count overflow"))?)
            .ok_or_else(|| anyhow::anyhow!("Directory overflow"))?;
        if data.len() < dir_end {
            bail!("SFNT table directory truncated");
        }

        let mut tables = BTreeMap::new();
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            let tag = [data[rec], data[rec + 1], data[rec + 2], data[rec + 3]];
            let offset = read_u32(data, rec + 8)? as usize;
            let length = read_u32(data, rec + 12)? as usize;
            let end = offset
                .checked_add(length)
                .ok_or_else(|| anyhow::anyhow!("Table {:?} offset overflow", std::str::from_utf8(&tag)))?;
            if end > data.len() {
                bail!("Table {:?} extends past end of file", std::str::from_utf8(&tag));
            }
            tables.insert(tag, data[offset..end].to_vec());
        }

        Ok(Self {
            sfnt_version,
            tables,
        })
    }

    pub fn get(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        self.tables.get(tag).map(|v| v.as_slice())
    }

    pub fn get_mut(&mut self, tag: &[u8; 4]) -> Option<&mut Vec<u8>> {
        self.tables.get_mut(tag)
    }

    pub fn set(&mut self, tag: [u8; 4], bytes: Vec<u8>) {
        self.tables.insert(tag, bytes);
    }

    /// Serializes the SFNT font with sorted table tags, 4-byte padding, exact per-table
    /// checksums, and recomputed `head.checkSumAdjustment`.
    pub fn build(&mut self) -> Result<Vec<u8>> {
        if let Some(head) = self.tables.get_mut(b"head") {
            if head.len() < 12 {
                bail!("Invalid head table length {}", head.len());
            }
            // Zero checkSumAdjustment before calculating whole-file checksum
            head[8..12].copy_from_slice(&0u32.to_be_bytes());
        }

        let num_tables = self.tables.len();
        if num_tables == 0 || num_tables > u16::MAX as usize {
            bail!("Invalid SFNT table count {num_tables}");
        }

        let (search_range, entry_selector, range_shift) = sfnt_search_params(num_tables as u16);
        let header_size = 12 + num_tables * 16;

        let mut total_size = header_size;
        for bytes in self.tables.values() {
            total_size = total_size
                .checked_add(pad4(bytes.len()))
                .ok_or_else(|| anyhow::anyhow!("Output font size overflow"))?;
        }

        let mut out = vec![0u8; total_size];
        write_u32(&mut out, 0, self.sfnt_version);
        write_u16(&mut out, 4, num_tables as u16);
        write_u16(&mut out, 6, search_range);
        write_u16(&mut out, 8, entry_selector);
        write_u16(&mut out, 10, range_shift);

        let mut data_cursor = header_size;
        let mut head_offset: Option<usize> = None;

        for (i, (tag, bytes)) in self.tables.iter().enumerate() {
            let checksum = table_checksum(bytes);
            let rec = 12 + i * 16;
            out[rec..rec + 4].copy_from_slice(tag);
            write_u32(&mut out, rec + 4, checksum);
            write_u32(&mut out, rec + 8, data_cursor as u32);
            write_u32(&mut out, rec + 12, bytes.len() as u32);

            if tag == b"head" {
                head_offset = Some(data_cursor);
            }
            out[data_cursor..data_cursor + bytes.len()].copy_from_slice(bytes);
            data_cursor += pad4(bytes.len());
        }

        if let Some(ho) = head_offset {
            let file_sum = table_checksum(&out);
            let adjustment = 0xB1B0_AFBAu32.wrapping_sub(file_sum);
            write_u32(&mut out, ho + 8, adjustment);
        }

        Ok(out)
    }
}

pub fn table_checksum(bytes: &[u8]) -> u32 {
    let mut sum: u32 = 0;
    let (chunks, rem) = bytes.as_chunks::<4>();
    for c in chunks {
        sum = sum.wrapping_add(u32::from_be_bytes(*c));
    }
    if !rem.is_empty() {
        let mut last = [0u8; 4];
        last[..rem.len()].copy_from_slice(rem);
        sum = sum.wrapping_add(u32::from_be_bytes(last));
    }
    sum
}

pub fn sfnt_search_params(num_tables: u16) -> (u16, u16, u16) {
    let mut max_pow2 = 1u16;
    let mut selector = 0u16;
    while max_pow2.saturating_mul(2) <= num_tables {
        max_pow2 *= 2;
        selector += 1;
    }
    let search_range = max_pow2 * 16;
    let range_shift = num_tables * 16 - search_range;
    (search_range, selector, range_shift)
}

#[inline]
pub fn pad4(n: usize) -> usize {
    (n + 3) & !3
}

#[inline]
pub fn read_u16(b: &[u8], off: usize) -> Result<u16> {
    let end = off.checked_add(2).ok_or_else(|| anyhow::anyhow!("Offset overflow"))?;
    if end > b.len() {
        bail!("Read u16 out of bounds at {off} (len {})", b.len());
    }
    Ok(u16::from_be_bytes([b[off], b[off + 1]]))
}

#[inline]
pub fn read_i16(b: &[u8], off: usize) -> Result<i16> {
    Ok(read_u16(b, off)? as i16)
}

#[inline]
pub fn read_u32(b: &[u8], off: usize) -> Result<u32> {
    let end = off.checked_add(4).ok_or_else(|| anyhow::anyhow!("Offset overflow"))?;
    if end > b.len() {
        bail!("Read u32 out of bounds at {off} (len {})", b.len());
    }
    Ok(u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]]))
}

#[inline]
pub fn read_i32(b: &[u8], off: usize) -> Result<i32> {
    Ok(read_u32(b, off)? as i32)
}

#[inline]
pub fn write_u16(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_be_bytes());
}

#[inline]
pub fn write_i16(b: &mut [u8], off: usize, v: i16) {
    write_u16(b, off, v as u16);
}

#[inline]
pub fn write_u32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_be_bytes());
}

#[inline]
pub fn write_i32(b: &mut [u8], off: usize, v: i32) {
    write_u32(b, off, v as u32);
}

pub fn f32_to_fixed(v: f32) -> i32 {
    (v * 65536.0).round() as i32
}

pub fn fixed_to_f32(v: i32) -> f32 {
    v as f32 / 65536.0
}
