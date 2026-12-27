use crate::font::sfnt::{read_u16, read_u32, write_u16, write_u32, SfntFont};
use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
struct LangSys {
    lookup_order_offset: u16,
    req_feature_index: u16,
    feature_indices: Vec<u16>,
}

#[derive(Debug, Clone)]
struct ScriptEntry {
    tag: [u8; 4],
    default_lang_sys: Option<LangSys>,
    lang_sys_records: Vec<([u8; 4], LangSys)>,
}

#[derive(Debug, Clone)]
struct FeatureEntry {
    tag: [u8; 4],
    lookup_indices: Vec<u16>,
}

/// Freezes requested OpenType GSUB feature tags (e.g. `tnum`, `ss01`, `cv01`, `zero`, `lnum`)
/// by promoting their lookup indices into the always-on `calt` feature attached to every
/// Script/LangSys. Rebuilds `ScriptList` and `FeatureList` cleanly while preserving `LookupList`
/// (and GSUB v1.1 `FeatureVariations` with remapped feature indices) byte-for-byte.
pub fn freeze_otl_features(font: &mut SfntFont, tags: &[String]) -> Result<bool> {
    let target_tags: BTreeSet<[u8; 4]> = tags
        .iter()
        .filter_map(|t| {
            let trimmed = t.trim();
            if trimmed.len() == 4 && trimmed.is_ascii() {
                let b = trimmed.as_bytes();
                Some([b[0], b[1], b[2], b[3]])
            } else {
                None
            }
        })
        .collect();

    if target_tags.is_empty() {
        return Ok(false);
    }

    let gsub = match font.get(b"GSUB") {
        Some(g) => g.to_vec(),
        None => return Ok(false),
    };

    if gsub.len() < 10 {
        bail!("GSUB table too short ({} bytes)", gsub.len());
    }

    let major = read_u16(&gsub, 0)?;
    let minor = read_u16(&gsub, 2)?;
    if major != 1 {
        bail!("Unsupported GSUB major version {major}");
    }
    let script_list_off = read_u16(&gsub, 4)? as usize;
    let feature_list_off = read_u16(&gsub, 6)? as usize;
    let lookup_list_off = read_u16(&gsub, 8)? as usize;
    let feature_variations_off = if minor >= 1 && gsub.len() >= 14 {
        let fv = read_u32(&gsub, 10)? as usize;
        if fv == 0 { None } else { Some(fv) }
    } else {
        None
    };

    let mut scripts = parse_script_list(&gsub, script_list_off)?;
    let mut features = parse_feature_list(&gsub, feature_list_off)?;

    // Collect deduplicated lookup indices from all matching requested feature tags.
    let mut lookups_to_freeze = BTreeSet::new();
    for feat in &features {
        if target_tags.contains(&feat.tag) {
            for &li in &feat.lookup_indices {
                lookups_to_freeze.insert(li);
            }
        }
    }

    if lookups_to_freeze.is_empty() {
        return Ok(false);
    }

    // Locate or create `calt` feature (always active by default in HarfBuzz / Skia / Minikin).
    let calt_tag = *b"calt";
    let (calt_index, index_remap) = if let Some(idx) = features.iter().position(|f| f.tag == calt_tag) {
        let feat = &mut features[idx];
        let mut combined: BTreeSet<u16> = feat.lookup_indices.iter().copied().collect();
        let before = combined.len();
        combined.extend(lookups_to_freeze.iter().copied());
        if combined.len() == before {
            return Ok(false);
        }
        feat.lookup_indices = combined.into_iter().collect();
        (idx as u16, None)
    } else {
        // Insert `calt` in sorted tag order (OpenType spec requires FeatureRecords sorted by tag).
        let insert_pos = features
            .iter()
            .position(|f| f.tag > calt_tag)
            .unwrap_or(features.len());
        let old_len = features.len();
        features.insert(
            insert_pos,
            FeatureEntry {
                tag: calt_tag,
                lookup_indices: lookups_to_freeze.into_iter().collect(),
            },
        );
        let mut remap = BTreeMap::new();
        for old_i in 0..old_len {
            let new_i = if old_i >= insert_pos { old_i + 1 } else { old_i };
            remap.insert(old_i as u16, new_i as u16);
        }
        (insert_pos as u16, Some(remap))
    };

    // Update all Script/LangSys feature index references and attach `calt_index`.
    for script in &mut scripts {
        if let Some(ref mut ls) = script.default_lang_sys {
            remap_and_attach(ls, calt_index, index_remap.as_ref());
        }
        for (_, ref mut ls) in &mut script.lang_sys_records {
            remap_and_attach(ls, calt_index, index_remap.as_ref());
        }
    }

    // Preserve LookupList (and FeatureVariations if present) byte-for-byte,
    // computing exact section bounds regardless of original table ordering.
    let mut section_starts = vec![script_list_off, feature_list_off, lookup_list_off, gsub.len()];
    if let Some(fv) = feature_variations_off {
        section_starts.push(fv);
    }
    let next_bound = |start: usize| -> usize {
        section_starts
            .iter()
            .copied()
            .filter(|&o| o > start && o <= gsub.len())
            .min()
            .unwrap_or(gsub.len())
    };

    let lookup_end = next_bound(lookup_list_off);
    if lookup_list_off > gsub.len() || lookup_end < lookup_list_off {
        bail!("Invalid GSUB LookupList bounds");
    }
    let lookup_bytes = &gsub[lookup_list_off..lookup_end];

    let mut feature_variations_bytes = feature_variations_off
        .filter(|&fv| fv < gsub.len())
        .map(|fv| gsub[fv..next_bound(fv)].to_vec());

    // If FeatureVariations is present and we shifted feature indices, remap its FeatureIndex fields.
    if let (Some(ref mut fv_buf), Some(ref remap)) = (&mut feature_variations_bytes, &index_remap) {
        remap_feature_variations(fv_buf, remap)?;
    }

    let script_bytes = serialize_script_list(&scripts)?;
    let feature_bytes = serialize_feature_list(&features)?;

    let header_len: usize = if feature_variations_bytes.is_some() { 14 } else { 10 };
    let new_script_off = header_len;
    let new_feature_off = new_script_off + script_bytes.len();
    let new_lookup_off = new_feature_off + feature_bytes.len();

    if new_lookup_off > u16::MAX as usize {
        bail!("Rebuilt GSUB table exceeds 16-bit offset limit ({new_lookup_off})");
    }

    let new_fv_off = feature_variations_bytes
        .as_ref()
        .map(|_| new_lookup_off + lookup_bytes.len());

    let mut out = vec![0u8; new_lookup_off + lookup_bytes.len() + feature_variations_bytes.as_ref().map_or(0, |b| b.len())];
    write_u16(&mut out, 0, 1);
    write_u16(&mut out, 2, if feature_variations_bytes.is_some() { 1 } else { 0 });
    write_u16(&mut out, 4, new_script_off as u16);
    write_u16(&mut out, 6, new_feature_off as u16);
    write_u16(&mut out, 8, new_lookup_off as u16);
    if let Some(fvo) = new_fv_off {
        write_u32(&mut out, 10, fvo as u32);
    }

    out[new_script_off..new_feature_off].copy_from_slice(&script_bytes);
    out[new_feature_off..new_lookup_off].copy_from_slice(&feature_bytes);
    out[new_lookup_off..new_lookup_off + lookup_bytes.len()].copy_from_slice(lookup_bytes);
    if let (Some(fvo), Some(fv_buf)) = (new_fv_off, feature_variations_bytes) {
        out[fvo..fvo + fv_buf.len()].copy_from_slice(&fv_buf);
    }

    font.set(*b"GSUB", out);
    Ok(true)
}

fn remap_and_attach(ls: &mut LangSys, calt_index: u16, remap: Option<&BTreeMap<u16, u16>>) {
    if let Some(map) = remap {
        if ls.req_feature_index != 0xFFFF {
            if let Some(&new_req) = map.get(&ls.req_feature_index) {
                ls.req_feature_index = new_req;
            }
        }
        for idx in &mut ls.feature_indices {
            if let Some(&new_i) = map.get(idx) {
                *idx = new_i;
            }
        }
    }
    if !ls.feature_indices.contains(&calt_index) {
        ls.feature_indices.push(calt_index);
        ls.feature_indices.sort_unstable();
    }
}

fn parse_script_list(data: &[u8], base: usize) -> Result<Vec<ScriptEntry>> {
    let count = read_u16(data, base)? as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let rec = base + 2 + i * 6;
        let tag = [data[rec], data[rec + 1], data[rec + 2], data[rec + 3]];
        let script_off = base + read_u16(data, rec + 4)? as usize;
        let def_ls_rel = read_u16(data, script_off)? as usize;
        let default_lang_sys = if def_ls_rel != 0 {
            Some(parse_lang_sys(data, script_off + def_ls_rel)?)
        } else {
            None
        };
        let ls_count = read_u16(data, script_off + 2)? as usize;
        let mut lang_sys_records = Vec::with_capacity(ls_count);
        for j in 0..ls_count {
            let lrec = script_off + 4 + j * 6;
            let ltag = [data[lrec], data[lrec + 1], data[lrec + 2], data[lrec + 3]];
            let ls_off = script_off + read_u16(data, lrec + 4)? as usize;
            lang_sys_records.push((ltag, parse_lang_sys(data, ls_off)?));
        }
        out.push(ScriptEntry {
            tag,
            default_lang_sys,
            lang_sys_records,
        });
    }
    Ok(out)
}

fn parse_lang_sys(data: &[u8], off: usize) -> Result<LangSys> {
    let lookup_order_offset = read_u16(data, off)?;
    let req_feature_index = read_u16(data, off + 2)?;
    let feat_count = read_u16(data, off + 4)? as usize;
    let mut feature_indices = Vec::with_capacity(feat_count);
    for i in 0..feat_count {
        feature_indices.push(read_u16(data, off + 6 + i * 2)?);
    }
    Ok(LangSys {
        lookup_order_offset,
        req_feature_index,
        feature_indices,
    })
}

fn parse_feature_list(data: &[u8], base: usize) -> Result<Vec<FeatureEntry>> {
    let count = read_u16(data, base)? as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let rec = base + 2 + i * 6;
        let tag = [data[rec], data[rec + 1], data[rec + 2], data[rec + 3]];
        let feat_off = base + read_u16(data, rec + 4)? as usize;
        let _feature_params_offset = read_u16(data, feat_off)?;
        let lookup_count = read_u16(data, feat_off + 2)? as usize;
        let mut lookup_indices = Vec::with_capacity(lookup_count);
        for j in 0..lookup_count {
            lookup_indices.push(read_u16(data, feat_off + 4 + j * 2)?);
        }
        out.push(FeatureEntry {
            tag,
            lookup_indices,
        });
    }
    Ok(out)
}

fn serialize_script_list(scripts: &[ScriptEntry]) -> Result<Vec<u8>> {
    let header_len = 2 + scripts.len() * 6;
    let mut out = vec![0u8; header_len];
    write_u16(&mut out, 0, scripts.len() as u16);

    for (i, s) in scripts.iter().enumerate() {
        let s_off = out.len();
        if s_off > u16::MAX as usize {
            bail!("ScriptList offset overflow");
        }
        let rec = 2 + i * 6;
        out[rec..rec + 4].copy_from_slice(&s.tag);
        write_u16(&mut out, rec + 4, s_off as u16);

        let s_header_len = 4 + s.lang_sys_records.len() * 6;
        out.resize(s_off + s_header_len, 0);
        write_u16(&mut out, s_off + 2, s.lang_sys_records.len() as u16);

        if let Some(ref def_ls) = s.default_lang_sys {
            let ls_rel = out.len() - s_off;
            write_u16(&mut out, s_off, ls_rel as u16);
            append_lang_sys(&mut out, def_ls);
        }
        for (j, (ltag, ls)) in s.lang_sys_records.iter().enumerate() {
            let ls_rel = out.len() - s_off;
            if ls_rel > u16::MAX as usize {
                bail!("LangSys offset overflow");
            }
            let lrec = s_off + 4 + j * 6;
            out[lrec..lrec + 4].copy_from_slice(ltag);
            write_u16(&mut out, lrec + 4, ls_rel as u16);
            append_lang_sys(&mut out, ls);
        }
    }
    Ok(out)
}

fn append_lang_sys(out: &mut Vec<u8>, ls: &LangSys) {
    let start = out.len();
    out.resize(start + 6 + ls.feature_indices.len() * 2, 0);
    write_u16(out, start, ls.lookup_order_offset);
    write_u16(out, start + 2, ls.req_feature_index);
    write_u16(out, start + 4, ls.feature_indices.len() as u16);
    for (i, &fi) in ls.feature_indices.iter().enumerate() {
        write_u16(out, start + 6 + i * 2, fi);
    }
}

fn serialize_feature_list(features: &[FeatureEntry]) -> Result<Vec<u8>> {
    let header_len = 2 + features.len() * 6;
    let mut out = vec![0u8; header_len];
    write_u16(&mut out, 0, features.len() as u16);

    for (i, f) in features.iter().enumerate() {
        let f_off = out.len();
        if f_off > u16::MAX as usize {
            bail!("FeatureList offset overflow");
        }
        let rec = 2 + i * 6;
        out[rec..rec + 4].copy_from_slice(&f.tag);
        write_u16(&mut out, rec + 4, f_off as u16);

        // Do not emit dangling featureParamsOffset values into a rebuilt FeatureList;
        // Android/HarfBuzz does not require UI feature parameter subtables and NULL (0)
        // is valid per OpenType spec.
        out.resize(f_off + 4 + f.lookup_indices.len() * 2, 0);
        write_u16(&mut out, f_off, 0);
        write_u16(&mut out, f_off + 2, f.lookup_indices.len() as u16);
        for (j, &li) in f.lookup_indices.iter().enumerate() {
            write_u16(&mut out, f_off + 4 + j * 2, li);
        }
    }
    Ok(out)
}

fn remap_feature_variations(fv: &mut [u8], remap: &BTreeMap<u16, u16>) -> Result<()> {
    if fv.len() < 8 {
        return Ok(());
    }
    let rec_count = read_u32(fv, 4)? as usize;
    for i in 0..rec_count {
        let rec = 8 + i * 8;
        if rec + 8 > fv.len() {
            break;
        }
        let sub_off = read_u32(fv, rec + 4)? as usize;
        if sub_off == 0 || sub_off + 6 > fv.len() {
            continue;
        }
        let sub_count = read_u16(fv, sub_off + 4)? as usize;
        for j in 0..sub_count {
            let srec = sub_off + 6 + j * 6;
            if srec + 6 > fv.len() {
                break;
            }
            let old_idx = read_u16(fv, srec)?;
            if let Some(&new_idx) = remap.get(&old_idx) {
                write_u16(fv, srec, new_idx);
            }
        }
    }
    Ok(())
}
