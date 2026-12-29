use crate::config::FontSlot;
use crate::font::inspect::{inspect_font_bytes, is_font_extension, FontMetadata};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use zip::ZipArchive;

const MAX_SINGLE_FONT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TOTAL_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct LoadedFont {
    pub metadata: FontMetadata,
    pub bytes: Vec<u8>,
    pub is_preferred: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlotSelection {
    pub slot: FontSlot,
    pub variable_upright: Option<String>,
    pub variable_italic: Option<String>,
    pub static_files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectReport {
    pub fonts: Vec<FontMetadata>,
    pub preferred_variable_pair: Option<(String, Option<String>)>,
    pub recommendations: Vec<SlotSelection>,
    pub warnings: Vec<String>,
}

pub fn load_font_sources(paths: &[PathBuf]) -> Result<(Vec<LoadedFont>, Vec<String>)> {
    let mut loaded = Vec::new();
    let mut warnings = Vec::new();

    for path in paths {
        if path.is_dir() {
            collect_dir(path, folder_slot_hint(path), &mut loaded, &mut warnings)?;
        } else if path.is_file() {
            let lower = path.to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".zip") {
                collect_zip(path, &mut loaded, &mut warnings)?;
            } else if is_font_extension(&lower) {
                let bytes = fs::read(path)
                    .with_context(|| format!("Failed reading font {}", path.display()))?;
                let name = file_name_str(path);
                let path_str = path.to_string_lossy().into_owned();
                match inspect_font_bytes(&bytes, &name, &path_str, None) {
                    Ok(metas) => {
                        for m in metas {
                            loaded.push(LoadedFont {
                                metadata: m,
                                bytes: bytes.clone(),
                                is_preferred: true,
                            });
                        }
                    }
                    Err(e) => warnings.push(format!("{name}: {e}")),
                }
            } else {
                warnings.push(format!("Skipping unsupported file: {}", path.display()));
            }
        } else {
            warnings.push(format!("Path does not exist: {}", path.display()));
        }
    }

    mark_google_fonts_preferences(&mut loaded);
    Ok((loaded, warnings))
}

pub fn build_inspect_report(loaded: &[LoadedFont], warnings: Vec<String>) -> InspectReport {
    let mut grouped: BTreeMap<FontSlot, SlotSelection> = BTreeMap::new();
    let mut preferred_vf_up: Option<String> = None;
    let mut preferred_vf_it: Option<String> = None;

    for lf in loaded.iter().filter(|l| l.is_preferred) {
        let m = &lf.metadata;
        let entry = grouped.entry(m.recommended_slot).or_insert_with(|| SlotSelection {
            slot: m.recommended_slot,
            variable_upright: None,
            variable_italic: None,
            static_files: BTreeMap::new(),
        });

        let label = m
            .archive_entry
            .clone()
            .unwrap_or_else(|| m.source_name.clone());

        if m.is_variable {
            if m.is_italic {
                if entry.variable_italic.is_none() {
                    entry.variable_italic = Some(label.clone());
                }
                if m.recommended_slot == FontSlot::SansSerif && preferred_vf_it.is_none() {
                    preferred_vf_it = Some(label);
                }
            } else {
                if entry.variable_upright.is_none() {
                    entry.variable_upright = Some(label.clone());
                }
                if m.recommended_slot == FontSlot::SansSerif && preferred_vf_up.is_none() {
                    preferred_vf_up = Some(label);
                }
            }
        } else {
            let key = if m.is_italic {
                format!("{}i", snap_weight(m.weight_class))
            } else {
                format!("{}", snap_weight(m.weight_class))
            };
            entry.static_files.entry(key).or_insert(label);
        }
    }

    let preferred_variable_pair = preferred_vf_up.map(|u| (u, preferred_vf_it));
    InspectReport {
        fonts: loaded.iter().map(|l| l.metadata.clone()).collect(),
        preferred_variable_pair,
        recommendations: grouped.into_values().collect(),
        warnings,
    }
}

fn folder_slot_hint(dir: &Path) -> Option<FontSlot> {
    let name = dir.file_name()?.to_string_lossy().to_ascii_lowercase();
    match name.as_str() {
        "sans" | "sans-serif" | "sans_serif" => Some(FontSlot::SansSerif),
        "serif" => Some(FontSlot::Serif),
        "mono" | "monospace" => Some(FontSlot::Monospace),
        "emoji" => Some(FontSlot::Emoji),
        _ => None,
    }
}

fn collect_dir(
    dir: &Path,
    slot_override: Option<FontSlot>,
    out: &mut Vec<LoadedFont>,
    warnings: &mut Vec<String>,
) -> Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .with_context(|| format!("Failed to read dir {}", dir.display()))?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .collect();
    entries.sort();

    for path in entries {
        if path.is_dir() {
            if let Some(dir_name) = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) {
                if dir_name == "backup" {
                    continue;
                }
            }
            let child_slot = folder_slot_hint(&path).or(slot_override);
            collect_dir(&path, child_slot, out, warnings)?;
        } else {
            let lower = path.to_string_lossy().to_ascii_lowercase();
            let start_idx = out.len();
            if lower.ends_with(".zip") {
                collect_zip(&path, out, warnings)?;
            } else if is_font_extension(&lower) {
                let bytes = fs::read(&path)
                    .with_context(|| format!("Failed reading {}", path.display()))?;
                let name = file_name_str(&path);
                let path_str = path.to_string_lossy().into_owned();
                match inspect_font_bytes(&bytes, &name, &path_str, None) {
                    Ok(metas) => {
                        for m in metas {
                            out.push(LoadedFont {
                                metadata: m,
                                bytes: bytes.clone(),
                                is_preferred: true,
                            });
                        }
                    }
                    Err(e) => warnings.push(format!("{name}: {e}")),
                }
            }
            if let Some(forced_slot) = slot_override {
                for lf in &mut out[start_idx..] {
                    lf.metadata.recommended_slot = forced_slot;
                }
            }
        }
    }
    Ok(())
}

pub fn collect_zip(zip_path: &Path, out: &mut Vec<LoadedFont>, warnings: &mut Vec<String>) -> Result<()> {
    let file = File::open(zip_path)
        .with_context(|| format!("Failed to open zip {}", zip_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("Invalid zip archive {}", zip_path.display()))?;

    let mut total_read: u64 = 0;
    let zip_path_str = zip_path.to_string_lossy().into_owned();

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry.name().replace('\\', "/");

        if !is_safe_archive_entry(&raw_name) {
            bail!("Unsafe archive entry path rejected: {raw_name}");
        }

        let base_name = raw_name.rsplit('/').next().unwrap_or(&raw_name);
        if raw_name.starts_with("__MACOSX/")
            || raw_name.contains("/__MACOSX/")
            || base_name.starts_with("._")
        {
            continue;
        }

        if !is_font_extension(base_name) {
            continue;
        }

        if entry.size() > MAX_SINGLE_FONT_BYTES {
            warnings.push(format!("Skipping oversized font entry ({} bytes): {raw_name}", entry.size()));
            continue;
        }

        // Bound actual decompressed bytes to defend against spoofed zip headers.
        let mut buf = Vec::new();
        let cap = MAX_SINGLE_FONT_BYTES.min(MAX_TOTAL_ARCHIVE_BYTES.saturating_sub(total_read));
        entry
            .by_ref()
            .take(cap + 1)
            .read_to_end(&mut buf)
            .with_context(|| format!("Failed decompressing {raw_name}"))?;
        if buf.len() as u64 > cap {
            bail!("Zip bomb protection triggered on entry {raw_name}");
        }
        total_read += buf.len() as u64;

        match inspect_font_bytes(&buf, base_name, &zip_path_str, Some(&raw_name)) {
            Ok(metas) => {
                for m in metas {
                    out.push(LoadedFont {
                        metadata: m,
                        bytes: buf.clone(),
                        is_preferred: true,
                    });
                }
            }
            Err(e) => warnings.push(format!("{raw_name}: {e}")),
        }
    }

    Ok(())
}

pub fn is_safe_archive_entry(entry_name: &str) -> bool {
    if entry_name.is_empty() || entry_name.starts_with('/') || entry_name.contains('\0') {
        return false;
    }
    let path = Path::new(entry_name);
    for comp in path.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
            _ => {}
        }
    }
    true
}

/// Prefers variable fonts over static copies per slot, and deduplicates static faces.
fn mark_google_fonts_preferences(loaded: &mut [LoadedFont]) {
    let mut slots_with_vf = std::collections::BTreeSet::new();
    for l in loaded.iter() {
        if l.metadata.is_variable && !is_static_archive_path(l.metadata.archive_entry.as_deref()) {
            slots_with_vf.insert(l.metadata.recommended_slot);
        }
    }

    for l in loaded.iter_mut() {
        if !l.metadata.is_variable && slots_with_vf.contains(&l.metadata.recommended_slot) {
            l.is_preferred = false;
        }
    }

    let mut best_by_key: BTreeMap<(FontSlot, String, u16, bool), (i32, usize)> = BTreeMap::new();
    for (idx, l) in loaded.iter().enumerate() {
        if l.metadata.is_variable || !l.is_preferred {
            continue;
        }
        let score = static_candidate_score(l);
        let key = (
            l.metadata.recommended_slot,
            l.metadata.family_name.to_ascii_lowercase(),
            snap_weight(l.metadata.weight_class),
            l.metadata.is_italic,
        );
        match best_by_key.get(&key) {
            Some(&(best_score, _)) if best_score >= score => {}
            _ => {
                best_by_key.insert(key, (score, idx));
            }
        }
    }

    if !best_by_key.is_empty() {
        for l in loaded.iter_mut() {
            if !l.metadata.is_variable {
                l.is_preferred = false;
            }
        }
        for (_, idx) in best_by_key.into_values() {
            loaded[idx].is_preferred = true;
        }
    }
}

/// Deduplicates static faces from `loaded` (ignoring VFs), preferring `.ttf` and optimal optical size.
pub fn select_static_faces(loaded: &[LoadedFont]) -> Vec<&LoadedFont> {
    let mut best_by_key: BTreeMap<(FontSlot, String, u16, bool), (i32, usize)> = BTreeMap::new();
    for (idx, l) in loaded.iter().enumerate() {
        if l.metadata.is_variable {
            continue;
        }
        let score = static_candidate_score(l);
        let key = (
            l.metadata.recommended_slot,
            l.metadata.family_name.to_ascii_lowercase(),
            snap_weight(l.metadata.weight_class),
            l.metadata.is_italic,
        );
        match best_by_key.get(&key) {
            Some(&(best_score, _)) if best_score >= score => {}
            _ => {
                best_by_key.insert(key, (score, idx));
            }
        }
    }
    best_by_key.into_values().map(|(_, idx)| &loaded[idx]).collect()
}

fn static_candidate_score(l: &LoadedFont) -> i32 {
    let ext_bonus = if l.metadata.source_name.to_ascii_lowercase().ends_with(".ttf") {
        10
    } else {
        0
    };
    optical_size_score(&l.metadata.source_name) + ext_bonus
}

fn is_static_archive_path(entry: Option<&str>) -> bool {
    let Some(raw) = entry else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();
    lower.contains("static/") || lower.starts_with("static/")
}

fn optical_size_score(name: &str) -> i32 {
    let lower = name.to_ascii_lowercase();
    if lower.contains("18pt") {
        100
    } else if lower.contains("16pt") {
        95
    } else if lower.contains("24pt") {
        90
    } else if lower.contains("14pt") {
        85
    } else if lower.contains("28pt") || lower.contains("36pt") || lower.contains("72pt") {
        40
    } else {
        110 // Prefer unprefixed optical size.
    }
}

pub fn snap_weight(w: u16) -> u16 {
    let clamped = w.clamp(100, 900);
    (((clamped + 50) / 100) * 100).clamp(100, 900)
}

fn file_name_str(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}
