use crate::font::sfnt::{pad4, sfnt_search_params, table_checksum, write_u16, write_u32, SfntFont};
use anyhow::{bail, Result};

/// Builds a valid OpenType Font Collection (`.ttc` v1.0) from one or more SFNT fonts.
/// Each face gets its own offset table with recomputed table offsets and `head.checkSumAdjustment`,
/// enabling optional Roboto/system TTC spoofing without AFDKO/otf2otc.
pub fn build_ttc(font_bytes_list: &[Vec<u8>]) -> Result<Vec<u8>> {
    if font_bytes_list.is_empty() {
        bail!("Cannot build TTC from empty font list");
    }

    let mut fonts: Vec<SfntFont> = Vec::with_capacity(font_bytes_list.len());
    for (i, bytes) in font_bytes_list.iter().enumerate() {
        let f = SfntFont::parse(bytes)
            .map_err(|e| anyhow::anyhow!("TTC face {i} parse error: {e}"))?;
        fonts.push(f);
    }

    let num_fonts = fonts.len();
    // TTC Header v1.0: tag(4) + major(2) + minor(2) + numFonts(4) + offsetTable[numFonts](4*N)
    let ttc_header_size = 12 + num_fonts * 4;

    let mut face_header_offsets = Vec::with_capacity(num_fonts);
    let mut cursor = ttc_header_size;
    for f in &fonts {
        face_header_offsets.push(cursor);
        cursor += 12 + f.tables.len() * 16;
    }

    let data_start = pad4(cursor);
    let mut table_data = Vec::new();
    let mut out = vec![0u8; data_start];

    out[0..4].copy_from_slice(b"ttcf");
    write_u16(&mut out, 4, 1);
    write_u16(&mut out, 6, 0);
    write_u32(&mut out, 8, num_fonts as u32);
    for (i, &fo) in face_header_offsets.iter().enumerate() {
        write_u32(&mut out, 12 + i * 4, fo as u32);
    }

    for (face_idx, f) in fonts.iter().enumerate() {
        let fo = face_header_offsets[face_idx];
        let num_tables = f.tables.len();
        let (sr, es, rs) = sfnt_search_params(num_tables as u16);
        write_u32(&mut out, fo, f.sfnt_version);
        write_u16(&mut out, fo + 4, num_tables as u16);
        write_u16(&mut out, fo + 6, sr);
        write_u16(&mut out, fo + 8, es);
        write_u16(&mut out, fo + 10, rs);

        for (ti, (tag, bytes)) in f.tables.iter().enumerate() {
            let mut copy = bytes.clone();
            if tag == b"head" && copy.len() >= 12 {
                copy[8..12].copy_from_slice(&0u32.to_be_bytes());
            }
            let abs_off = data_start + table_data.len();
            let csum = table_checksum(&copy);

            let rec = fo + 12 + ti * 16;
            out[rec..rec + 4].copy_from_slice(tag);
            write_u32(&mut out, rec + 4, csum);
            write_u32(&mut out, rec + 8, abs_off as u32);
            write_u32(&mut out, rec + 12, copy.len() as u32);

            table_data.extend_from_slice(&copy);
            let padded = pad4(copy.len());
            if padded > copy.len() {
                table_data.resize(table_data.len() + (padded - copy.len()), 0);
            }
        }
    }

    out.extend_from_slice(&table_data);
    Ok(out)
}
