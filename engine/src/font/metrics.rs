use crate::font::sfnt::{f32_to_fixed, fixed_to_f32, read_i16, read_i32, read_u16, write_i16, write_i32, write_u16, SfntFont};
use anyhow::{bail, Result};
use std::collections::BTreeMap;

/// Scales `hhea` and `OS/2` vertical line-height metrics proportionally while preserving
/// baseline alignment. `factor` is clamped to `0.5..=2.0`.
pub fn scale_line_height(font: &mut SfntFont, factor: f32) -> Result<bool> {
    let factor = factor.clamp(0.5, 2.0);
    if (factor - 1.0).abs() < 0.001 {
        return Ok(false);
    }

    let mut changed = false;

    if let Some(hhea) = font.get_mut(b"hhea") {
        if hhea.len() >= 10 {
            let asc = read_i16(hhea, 4)?;
            let desc = read_i16(hhea, 6)?;
            let gap = read_i16(hhea, 8)?;
            write_i16(hhea, 4, scale_i16(asc, factor));
            write_i16(hhea, 6, scale_i16(desc, factor));
            write_i16(hhea, 8, scale_i16(gap, factor));
            changed = true;
        }
    }

    if let Some(os2) = font.get_mut(b"OS/2") {
        // OS/2 v0+ has sTypoAscender(68), sTypoDescender(70), sTypoLineGap(72),
        // usWinAscent(74), usWinDescent(76).
        if os2.len() >= 78 {
            let typo_asc = read_i16(os2, 68)?;
            let typo_desc = read_i16(os2, 70)?;
            let typo_gap = read_i16(os2, 72)?;
            let win_asc = read_u16(os2, 74)?;
            let win_desc = read_u16(os2, 76)?;
            write_i16(os2, 68, scale_i16(typo_asc, factor));
            write_i16(os2, 70, scale_i16(typo_desc, factor));
            write_i16(os2, 72, scale_i16(typo_gap, factor));
            write_u16(os2, 74, scale_u16(win_asc, factor));
            write_u16(os2, 76, scale_u16(win_desc, factor));
            changed = true;
        }
    }

    Ok(changed)
}

/// Patches variable-font `fvar` default axis coordinates and optionally normalizes
/// `OS/2.usWeightClass` to 400 (replaces OMF's `fontfix`).
pub fn patch_vf_defaults(
    font: &mut SfntFont,
    axis_overrides: &BTreeMap<String, f32>,
    normalize_weight_400: bool,
) -> Result<bool> {
    let mut changed = false;

    if let Some(fvar) = font.get_mut(b"fvar") {
        if fvar.len() >= 16 {
            let axes_offset = read_u16(fvar, 4)? as usize;
            let axis_count = read_u16(fvar, 8)? as usize;
            let axis_size = read_u16(fvar, 10)? as usize;
            if axis_size >= 20 {
                for i in 0..axis_count {
                    let rec = axes_offset + i * axis_size;
                    if rec + 20 > fvar.len() {
                        bail!("Truncated fvar axis record {i}");
                    }
                    let tag_bytes = [fvar[rec], fvar[rec + 1], fvar[rec + 2], fvar[rec + 3]];
                    let tag = String::from_utf8_lossy(&tag_bytes).into_owned();
                    let min_val = fixed_to_f32(read_i32(fvar, rec + 4)?);
                    let cur_def = fixed_to_f32(read_i32(fvar, rec + 8)?);
                    let max_val = fixed_to_f32(read_i32(fvar, rec + 12)?);

                    let target = if let Some(&v) = axis_overrides.get(&tag) {
                        Some(v.clamp(min_val, max_val))
                    } else if normalize_weight_400 && tag == "wght" && min_val <= 400.0 && max_val >= 400.0 {
                        Some(400.0)
                    } else {
                        None
                    };

                    if let Some(new_val) = target {
                        if (new_val - cur_def).abs() > 0.001 {
                            write_i32(fvar, rec + 8, f32_to_fixed(new_val));
                            changed = true;
                        }
                    }
                }
            }
        }
    }

    if normalize_weight_400 && font.get(b"fvar").is_some() {
        if let Some(os2) = font.get_mut(b"OS/2") {
            if os2.len() >= 6 {
                let wc = read_u16(os2, 4)?;
                if wc != 400 {
                    write_u16(os2, 4, 400);
                    changed = true;
                }
            }
        }
    }

    Ok(changed)
}

#[inline]
fn scale_i16(v: i16, factor: f32) -> i16 {
    (v as f32 * factor).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16
}

#[inline]
fn scale_u16(v: u16, factor: f32) -> u16 {
    (v as f32 * factor).round().clamp(0.0, u16::MAX as f32) as u16
}
