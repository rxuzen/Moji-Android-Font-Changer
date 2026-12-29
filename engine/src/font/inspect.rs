use crate::config::FontSlot;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use ttf_parser::{fonts_in_collection, name_id, Face, Tag};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxisInfo {
    pub tag: String,
    pub name: Option<String>,
    pub min: f32,
    pub default: f32,
    pub max: f32,
    pub hidden: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedInstanceInfo {
    pub name: Option<String>,
    pub coordinates: Vec<(String, f32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FontMetrics {
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FontMetadata {
    pub source_name: String,
    pub source_path: String,
    pub archive_entry: Option<String>,
    pub face_index: u32,
    pub family_name: String,
    pub subfamily_name: String,
    pub postscript_name: Option<String>,
    pub version: Option<String>,
    pub weight_class: u16,
    pub width_class: u16,
    pub is_condensed: bool,
    pub is_italic: bool,
    pub is_monospace: bool,
    pub is_variable: bool,
    pub is_emoji: bool,
    pub axes: Vec<AxisInfo>,
    pub named_instances: Vec<NamedInstanceInfo>,
    pub otl_features: Vec<String>,
    pub metrics: FontMetrics,
    pub recommended_slot: FontSlot,
}

pub fn inspect_font_bytes(
    bytes: &[u8],
    source_name: &str,
    source_path: &str,
    archive_entry: Option<&str>,
) -> Result<Vec<FontMetadata>> {
    let count = fonts_in_collection(bytes).unwrap_or(1);
    if count == 0 {
        bail!("No valid font faces found in {source_name}");
    }
    let mut results = Vec::with_capacity(count as usize);
    for idx in 0..count {
        let face = Face::parse(bytes, idx)
            .map_err(|e| anyhow::anyhow!("Failed parsing face {idx} of {source_name}: {e:?}"))?;
        results.push(extract_face_metadata(&face, idx, source_name, source_path, archive_entry));
    }
    Ok(results)
}

fn extract_face_metadata(
    face: &Face<'_>,
    face_index: u32,
    source_name: &str,
    source_path: &str,
    archive_entry: Option<&str>,
) -> FontMetadata {
    let typo_family = read_name(face, name_id::TYPOGRAPHIC_FAMILY);
    let legacy_family = read_name(face, name_id::FAMILY);
    let family_name = typo_family
        .or(legacy_family)
        .unwrap_or_else(|| strip_ext(source_name).to_string());

    let typo_sub = read_name(face, name_id::TYPOGRAPHIC_SUBFAMILY);
    let legacy_sub = read_name(face, name_id::SUBFAMILY);
    let subfamily_name = typo_sub.or(legacy_sub).unwrap_or_else(|| "Regular".to_string());

    let postscript_name = read_name(face, name_id::POST_SCRIPT_NAME);
    let version = read_name(face, name_id::VERSION);

    let weight_class = face.weight().to_number();
    let width_class = face.width().to_number();
    let is_italic = face.is_italic() || face.is_oblique();
    let is_monospace = face.is_monospaced();

    let name_lower = format!("{} {} {}", family_name, subfamily_name, source_name).to_lowercase();
    let is_condensed = width_class <= 3
        || name_lower.contains("condensed")
        || name_lower.contains("narrow");

    let is_variable = face.is_variable();
    let axes: Vec<AxisInfo> = face
        .variation_axes()
        .into_iter()
        .map(|a| AxisInfo {
            tag: a.tag.to_string(),
            name: read_name(face, a.name_id),
            min: a.min_value,
            default: a.def_value,
            max: a.max_value,
            hidden: a.hidden,
        })
        .collect();

    let named_instances = Vec::new();

    let mut otl_set = BTreeSet::new();
    if let Some(gsub) = face.tables().gsub {
        for feature in gsub.features {
            otl_set.insert(feature.tag.to_string());
        }
    }
    let otl_features: Vec<String> = otl_set.into_iter().collect();

    let raw = face.raw_face();
    let is_emoji = raw.table(Tag::from_bytes(b"COLR")).is_some()
        || raw.table(Tag::from_bytes(b"CBDT")).is_some()
        || raw.table(Tag::from_bytes(b"sbix")).is_some()
        || raw.table(Tag::from_bytes(b"SVG ")).is_some()
        || name_lower.contains("emoji");

    let recommended_slot = if is_emoji {
        FontSlot::Emoji
    } else if is_monospace {
        if name_lower.contains("serif") || name_lower.contains("cutive") {
            FontSlot::SerifMonospace
        } else {
            FontSlot::Monospace
        }
    } else if is_serif_name(&name_lower) {
        FontSlot::Serif
    } else if is_condensed {
        FontSlot::SansSerifCondensed
    } else {
        FontSlot::SansSerif
    };

    let metrics = FontMetrics {
        units_per_em: face.units_per_em(),
        ascender: face.ascender(),
        descender: face.descender(),
        line_gap: face.line_gap(),
    };

    FontMetadata {
        source_name: source_name.to_string(),
        source_path: source_path.to_string(),
        archive_entry: archive_entry.map(|s| s.to_string()),
        face_index,
        family_name,
        subfamily_name,
        postscript_name,
        version,
        weight_class,
        width_class,
        is_condensed,
        is_italic,
        is_monospace,
        is_variable,
        is_emoji,
        axes,
        named_instances,
        otl_features,
        metrics,
        recommended_slot,
    }
}

fn read_name(face: &Face<'_>, id: u16) -> Option<String> {
    face.names()
        .into_iter()
        .find(|n| n.name_id == id && n.is_unicode())
        .and_then(|n| n.to_string())
        .or_else(|| {
            face.names()
                .into_iter()
                .find(|n| n.name_id == id)
                .and_then(|n| n.to_string())
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn is_serif_name(lower: &str) -> bool {
    if lower.contains("sans-serif") || lower.contains("sans serif") || lower.contains("sans") {
        return false;
    }
    lower.contains("serif")
        || lower.contains("garamond")
        || lower.contains("georgia")
        || lower.contains("merriweather")
        || lower.contains("playfair")
        || lower.contains("baskerville")
        || lower.contains("times")
        || lower.contains("literata")
        || lower.contains("source serif")
}

pub fn strip_ext(name: &str) -> &str {
    name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(name)
}

pub fn is_font_extension(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".ttf") || lower.ends_with(".otf") || lower.ends_with(".ttc")
}
