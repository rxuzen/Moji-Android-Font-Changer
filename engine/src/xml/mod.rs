pub mod fallback;
pub mod legacy;
pub mod oneui;
pub mod pixel;

use anyhow::{Context, Result};
use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::Writer;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

/// Describes a resolved custom font family ready to emit into Android XML files.
#[derive(Debug, Clone)]
pub enum ResolvedFamily {
    Variable {
        upright_file: String,
        italic_file: Option<String>,
        /// True if upright VF natively exposes an `ital` axis.
        has_ital_axis: bool,
        /// Axis tags actually defined in the upright VF's `fvar` table (empty = unrestricted).
        available_axes: BTreeSet<String>,
        /// Fixed non-wght/ital axes (e.g. `wdth`, `opsz`, `GRAD`, `slnt`), plus optional `wght` boost target.
        fixed_axes: BTreeMap<String, f32>,
    },
    Static {
        /// Map from `(weight, italic)` -> filename.
        faces: BTreeMap<(u16, bool), String>,
    },
}

impl ResolvedFamily {
    /// Returns true if the variable font defines `tag` (or if `available_axes` was not populated).
    pub fn supports_axis(&self, tag: &str) -> bool {
        match self {
            ResolvedFamily::Variable { available_axes, .. } => {
                available_axes.is_empty() || available_axes.contains(tag)
            }
            ResolvedFamily::Static { .. } => false,
        }
    }

    /// Computes effective `wght` axis value applying any user `wght` boost relative to 400.
    pub fn effective_wght(&self, base_weight: u16) -> f32 {
        let delta = match self {
            ResolvedFamily::Variable { fixed_axes, .. } => fixed_axes
                .get("wght")
                .map(|&v| v - 400.0)
                .unwrap_or(0.0),
            ResolvedFamily::Static { .. } => 0.0,
        };
        (base_weight as f32 + delta).clamp(100.0, 900.0)
    }
    pub fn primary_file(&self) -> Option<&str> {
        match self {
            ResolvedFamily::Variable { upright_file, .. } => Some(upright_file.as_str()),
            ResolvedFamily::Static { faces } => faces
                .get(&(400, false))
                .or_else(|| faces.values().next())
                .map(|s| s.as_str()),
        }
    }

    pub fn italic_file(&self) -> Option<&str> {
        match self {
            ResolvedFamily::Variable {
                upright_file,
                italic_file,
                ..
            } => italic_file.as_deref().or(Some(upright_file.as_str())),
            ResolvedFamily::Static { faces } => faces
                .get(&(400, true))
                .or_else(|| faces.get(&(400, false)))
                .or_else(|| faces.values().next())
                .map(|s| s.as_str()),
        }
    }

    /// Selects the closest available static face for a target `(weight, italic)`.
    pub fn pick_static_face(&self, target_weight: u16, target_italic: bool) -> Option<&str> {
        match self {
            ResolvedFamily::Variable {
                upright_file,
                italic_file,
                ..
            } => {
                if target_italic {
                    italic_file.as_deref().or(Some(upright_file.as_str()))
                } else {
                    Some(upright_file.as_str())
                }
            }
            ResolvedFamily::Static { faces } => {
                if let Some(exact) = faces.get(&(target_weight, target_italic)) {
                    return Some(exact.as_str());
                }
                faces
                    .iter()
                    .min_by_key(|((w, it), _)| {
                        let style_penalty = if *it == target_italic { 0 } else { 1000 };
                        let diff = (*w as i32 - target_weight as i32).unsigned_abs();
                        style_penalty + diff
                    })
                    .map(|(_, f)| f.as_str())
            }
        }
    }
}

/// Complete map of resolved font families to inject into AOSP/Pixel/OneUI XMLs.
#[derive(Debug, Clone, Default)]
pub struct ResolvedFontSet {
    pub sans_serif: Option<ResolvedFamily>,
    pub sans_serif_condensed: Option<ResolvedFamily>,
    pub serif: Option<ResolvedFamily>,
    pub monospace: Option<ResolvedFamily>,
    pub serif_monospace: Option<ResolvedFamily>,
    pub emoji: Option<String>,
    pub lockscreen_clock: Option<ResolvedFamily>,
    pub oneui_sec_num: Option<ResolvedFamily>,
}

/// Helper to read an XML attribute value as UTF-8 string.
pub fn attr_value(e: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.as_ref() == name {
            return String::from_utf8(attr.value.into_owned()).ok();
        }
    }
    None
}

/// Writes an Android 15/16 `font_fallback.xml` `<font>` element.
/// Strictly restricts `supportedAxes` to `wght` and/or `ital`; other axes become `<axis>` children.
pub fn write_fallback_family_fonts(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    fam: &ResolvedFamily,
    override_wdth: Option<f32>,
    fallback_for: Option<&str>,
    fixed_single_weight: Option<u16>,
) -> Result<()> {
    match fam {
        ResolvedFamily::Variable {
            upright_file,
            italic_file,
            has_ital_axis,
            available_axes,
            fixed_axes,
        } => {
            if let Some(fw) = fixed_single_weight {
                // e.g. `sec-no-flip` pins weight=400 and 700 explicitly
                let eff_w = fam.effective_wght(fw);
                for w in [400u16, 700u16] {
                    let mut font_el = BytesStart::new("font");
                    font_el.push_attribute(("weight", w.to_string().as_str()));
                    font_el.push_attribute(("style", "normal"));
                    if let Some(ff) = fallback_for {
                        font_el.push_attribute(("fallbackFor", ff));
                    }
                    writer.write_event(Event::Start(font_el))?;
                    writer.write_event(Event::Text(BytesText::new(upright_file)))?;
                    if *has_ital_axis {
                        write_axis(writer, "ital", 0.0)?;
                    }
                    write_axis(writer, "wght", eff_w)?;
                    if let Some(wd) = override_wdth {
                        if available_axes.is_empty() || available_axes.contains("wdth") {
                            write_axis(writer, "wdth", wd)?;
                        }
                    }
                    for (tag, val) in fixed_axes {
                        if tag != "wght"
                            && tag != "ital"
                            && !(override_wdth.is_some() && tag == "wdth")
                            && (available_axes.is_empty() || available_axes.contains(tag))
                        {
                            write_axis(writer, tag, *val)?;
                        }
                    }
                    writer.write_event(Event::End(BytesEnd::new("font")))?;
                }
                return Ok(());
            }

            let supported = if *has_ital_axis && italic_file.is_none() {
                "wght,ital"
            } else {
                "wght"
            };

            // Upright VF entry
            write_vf_fallback_font(
                writer,
                upright_file,
                supported,
                if italic_file.is_some() { Some("normal") } else { None },
                fallback_for,
                available_axes,
                fixed_axes,
                override_wdth,
            )?;

            // Dedicated italic VF entry when present
            if let Some(it_file) = italic_file {
                write_vf_fallback_font(
                    writer,
                    it_file,
                    "wght",
                    Some("italic"),
                    fallback_for,
                    available_axes,
                    fixed_axes,
                    override_wdth,
                )?;
            }
        }
        ResolvedFamily::Static { faces } => {
            for ((w, is_it), filename) in faces {
                let mut font_el = BytesStart::new("font");
                font_el.push_attribute(("weight", w.to_string().as_str()));
                font_el.push_attribute(("style", if *is_it { "italic" } else { "normal" }));
                if let Some(ff) = fallback_for {
                    font_el.push_attribute(("fallbackFor", ff));
                }
                writer.write_event(Event::Start(font_el))?;
                writer.write_event(Event::Text(BytesText::new(filename)))?;
                writer.write_event(Event::End(BytesEnd::new("font")))?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write_vf_fallback_font(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    filename: &str,
    supported_axes: &str,
    style: Option<&str>,
    fallback_for: Option<&str>,
    available_axes: &BTreeSet<String>,
    fixed_axes: &BTreeMap<String, f32>,
    override_wdth: Option<f32>,
) -> Result<()> {
    let mut font_el = BytesStart::new("font");
    if let Some(st) = style {
        font_el.push_attribute(("style", st));
    }
    font_el.push_attribute(("supportedAxes", supported_axes));
    if let Some(ff) = fallback_for {
        font_el.push_attribute(("fallbackFor", ff));
    }
    writer.write_event(Event::Start(font_el))?;
    writer.write_event(Event::Text(BytesText::new(filename)))?;

    if let Some(wdth) = override_wdth {
        if available_axes.is_empty() || available_axes.contains("wdth") {
            write_axis(writer, "wdth", wdth)?;
        }
    }
    for (tag, val) in fixed_axes {
        // Only non-supportedAxes tags supported by the font go as fixed <axis> children.
        if tag == "wght" || tag == "ital" {
            continue;
        }
        if override_wdth.is_some() && tag == "wdth" {
            continue;
        }
        if !available_axes.is_empty() && !available_axes.contains(tag) {
            continue;
        }
        write_axis(writer, tag, *val)?;
    }
    writer.write_event(Event::End(BytesEnd::new("font")))?;
    Ok(())
}

/// Writes legacy `fonts.xml` `<font>` elements (explicit 100..900 weight matrix for VFs).
pub fn write_legacy_family_fonts(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    fam: &ResolvedFamily,
    override_wdth: Option<f32>,
    fixed_single_weight: Option<u16>,
) -> Result<()> {
    match fam {
        ResolvedFamily::Variable {
            upright_file,
            italic_file,
            has_ital_axis,
            available_axes,
            fixed_axes,
        } => {
            if let Some(fw) = fixed_single_weight {
                let eff_w = fam.effective_wght(fw);
                for w in [400u16, 700u16] {
                    write_legacy_vf_entry(
                        writer,
                        upright_file,
                        w,
                        false,
                        *has_ital_axis,
                        eff_w,
                        override_wdth,
                        available_axes,
                        fixed_axes,
                    )?;
                }
                return Ok(());
            }

            let weights = [100u16, 200, 300, 400, 500, 600, 700, 800, 900];
            for &w in &weights {
                write_legacy_vf_entry(
                    writer,
                    upright_file,
                    w,
                    false,
                    *has_ital_axis,
                    fam.effective_wght(w),
                    override_wdth,
                    available_axes,
                    fixed_axes,
                )?;
            }
            if let Some(it_file) = italic_file {
                for &w in &weights {
                    write_legacy_vf_entry(
                        writer,
                        it_file,
                        w,
                        true,
                        false,
                        fam.effective_wght(w),
                        override_wdth,
                        available_axes,
                        fixed_axes,
                    )?;
                }
            } else if *has_ital_axis {
                for &w in &weights {
                    write_legacy_vf_entry(
                        writer,
                        upright_file,
                        w,
                        true,
                        true,
                        fam.effective_wght(w),
                        override_wdth,
                        available_axes,
                        fixed_axes,
                    )?;
                }
            }
        }
        ResolvedFamily::Static { faces } => {
            for ((w, is_it), filename) in faces {
                let mut font_el = BytesStart::new("font");
                font_el.push_attribute(("weight", w.to_string().as_str()));
                font_el.push_attribute(("style", if *is_it { "italic" } else { "normal" }));
                writer.write_event(Event::Start(font_el))?;
                writer.write_event(Event::Text(BytesText::new(filename)))?;
                writer.write_event(Event::End(BytesEnd::new("font")))?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write_legacy_vf_entry(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    filename: &str,
    weight: u16,
    is_italic: bool,
    emit_ital_axis: bool,
    wght_axis: f32,
    override_wdth: Option<f32>,
    available_axes: &BTreeSet<String>,
    fixed_axes: &BTreeMap<String, f32>,
) -> Result<()> {
    let mut font_el = BytesStart::new("font");
    font_el.push_attribute(("weight", weight.to_string().as_str()));
    font_el.push_attribute(("style", if is_italic { "italic" } else { "normal" }));
    writer.write_event(Event::Start(font_el))?;
    writer.write_event(Event::Text(BytesText::new(filename)))?;

    if emit_ital_axis {
        write_axis(writer, "ital", if is_italic { 1.0 } else { 0.0 })?;
    }
    if let Some(wd) = override_wdth {
        if available_axes.is_empty() || available_axes.contains("wdth") {
            write_axis(writer, "wdth", wd)?;
        }
    }
    write_axis(writer, "wght", wght_axis)?;
    for (tag, val) in fixed_axes {
        if tag == "wght" || tag == "ital" {
            continue;
        }
        if override_wdth.is_some() && tag == "wdth" {
            continue;
        }
        if !available_axes.is_empty() && !available_axes.contains(tag) {
            continue;
        }
        write_axis(writer, tag, *val)?;
    }
    writer.write_event(Event::End(BytesEnd::new("font")))?;
    Ok(())
}

pub fn write_axis(writer: &mut Writer<Cursor<Vec<u8>>>, tag: &str, value: f32) -> Result<()> {
    let mut axis = BytesStart::new("axis");
    axis.push_attribute(("tag", tag));
    let formatted = format_axis_value(value);
    axis.push_attribute(("stylevalue", formatted.as_str()));
    writer.write_event(Event::Empty(axis))?;
    Ok(())
}

fn format_axis_value(v: f32) -> String {
    if (v.fract()).abs() < 0.001 {
        format!("{:.1}", v)
    } else {
        format!("{:.2}", v)
    }
}

pub fn finalize_xml(writer: Writer<Cursor<Vec<u8>>>) -> Result<String> {
    let bytes = writer.into_inner().into_inner();
    let s = String::from_utf8(bytes).context("Generated XML is not valid UTF-8")?;
    Ok(s.replace("\r\n", "\n"))
}

pub fn write_emoji_font(writer: &mut Writer<Cursor<Vec<u8>>>, filename: &str) -> Result<()> {
    let mut font_el = BytesStart::new("font");
    font_el.push_attribute(("weight", "400"));
    font_el.push_attribute(("style", "normal"));
    writer.write_event(Event::Start(font_el))?;
    writer.write_event(Event::Text(BytesText::new(filename)))?;
    writer.write_event(Event::End(BytesEnd::new("font")))?;
    Ok(())
}

pub fn skip_until_end(
    reader: &mut quick_xml::Reader<&[u8]>,
    end_tag: &[u8],
    buf: &mut Vec<u8>,
) -> Result<()> {
    let mut depth = 1usize;
    loop {
        buf.clear();
        match reader.read_event_into(buf)? {
            Event::Start(ref e) if e.name().as_ref() == end_tag => depth += 1,
            Event::End(ref e) if e.name().as_ref() == end_tag => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(())
}
