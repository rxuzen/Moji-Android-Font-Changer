use crate::config::PixelPreset;
use crate::xml::{
    attr_value, finalize_xml, skip_until_end, write_axis, write_legacy_family_fonts,
    ResolvedFamily, ResolvedFontSet,
};
use anyhow::Result;
use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use std::io::Cursor;

/// Patches AOSP / Pixel `/product/etc/fonts_customization.xml` covering:
/// - `google-sans`, `google-sans-medium`, `google-sans-bold`
/// - `google-sans-text*`
/// - `<family-list name="google-sans-flex">`
/// - All `variable-{display,headline,title,label,body}-*` & `*-emphasized*` families (preserving stock weights)
/// - Optional Lock Screen Clock (`google-sans-clock`, `google-sans-flex-clock`)
pub fn patch_fonts_customization_xml(
    xml: &str,
    fonts: &ResolvedFontSet,
    preset: PixelPreset,
    replace_clock: bool,
) -> Result<String> {
    if preset == PixelPreset::KeepGoogleSans && !replace_clock {
        return Ok(xml.to_string());
    }

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let ev = reader.read_event_into(&mut buf)?.into_owned();
        match ev {
            Event::Start(ref e) if e.name().as_ref() == b"family-list" => {
                let name = attr_value(e, b"name").unwrap_or_default();
                let target = if is_clock_family(&name) && replace_clock {
                    fonts.lockscreen_clock.as_ref().or(fonts.sans_serif.as_ref())
                } else if name == "google-sans-flex" && preset == PixelPreset::ReplaceAll {
                    fonts.sans_serif.as_ref()
                } else {
                    None
                };

                if let Some(fam) = target {
                    skip_until_end(&mut reader, b"family-list", &mut buf)?;
                    writer.write_event(Event::Start(e.clone()))?;
                    writer.write_event(Event::Text(BytesText::new("\n    ")))?;
                    writer.write_event(Event::Start(BytesStart::new("family")))?;
                    writer.write_event(Event::Text(BytesText::new("\n      ")))?;
                    write_legacy_family_fonts(&mut writer, fam, None, None)?;
                    writer.write_event(Event::Text(BytesText::new("\n    ")))?;
                    writer.write_event(Event::End(BytesEnd::new("family")))?;
                    writer.write_event(Event::Text(BytesText::new("\n  ")))?;
                    writer.write_event(Event::End(BytesEnd::new("family-list")))?;
                    continue;
                }

                writer.write_event(Event::Start(e.clone()))?;
            }
            Event::Start(ref e) if e.name().as_ref() == b"family" => {
                let name = attr_value(e, b"name").unwrap_or_default();
                if let Some(fam) = resolve_custom_family(&name, fonts, preset, replace_clock) {
                    let target_w = preferred_weight_for_named_family(&name);
                    let target_it = name.ends_with("-italic");
                    let opsz = preferred_opsz_for_variable_family(&name);
                    let stock_entries = if target_w.is_none() && name.starts_with("variable-") {
                        collect_stock_family_entries(&mut reader, &mut buf)?
                    } else {
                        skip_until_end(&mut reader, b"family", &mut buf)?;
                        Vec::new()
                    };
                    writer.write_event(Event::Start(e.clone()))?;
                    writer.write_event(Event::Text(BytesText::new("\n    ")))?;
                    if let Some(w) = target_w {
                        write_single_style_family(&mut writer, fam, w, target_it, opsz)?;
                    } else if name.starts_with("variable-") {
                        write_variable_pixel_family(&mut writer, fam, &name, opsz, &stock_entries)?;
                    } else {
                        write_legacy_family_fonts(&mut writer, fam, None, None)?;
                    }
                    writer.write_event(Event::Text(BytesText::new("\n  ")))?;
                    writer.write_event(Event::End(BytesEnd::new("family")))?;
                    continue;
                }
                writer.write_event(Event::Start(e.clone()))?;
            }
            Event::Empty(ref e) if e.name().as_ref() == b"alias" => {
                // Sanitize broken stock self-referencing aliases (e.g. name="lustria" to="lustria").
                let name = attr_value(e, b"name").unwrap_or_default();
                let to = attr_value(e, b"to").unwrap_or_default();
                if !name.is_empty() && name == to {
                    continue;
                }
                writer.write_event(Event::Empty(e.clone()))?;
            }
            Event::Eof => break,
            other => writer.write_event(other)?,
        }
    }

    finalize_xml(writer)
}

/// Collects unique `(weight, is_italic)` pairs from a stock `<family>` in order,
/// consuming events up to its matching `</family>`.
fn collect_stock_family_entries(
    reader: &mut Reader<&[u8]>,
    buf: &mut Vec<u8>,
) -> Result<Vec<(u16, bool)>> {
    let mut entries = Vec::new();
    let mut depth = 1usize;
    loop {
        buf.clear();
        match reader.read_event_into(buf)? {
            Event::Start(ref e) => {
                if e.name().as_ref() == b"family" {
                    depth += 1;
                } else if e.name().as_ref() == b"font" && depth == 1 {
                    let weight = attr_value(e, b"weight")
                        .and_then(|s| s.trim().parse::<u16>().ok())
                        .unwrap_or(400);
                    let is_italic = attr_value(e, b"style")
                        .map(|s| s.eq_ignore_ascii_case("italic"))
                        .unwrap_or(false);
                    if !entries.contains(&(weight, is_italic)) {
                        entries.push((weight, is_italic));
                    }
                }
            }
            Event::End(ref e) if e.name().as_ref() == b"family" => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(entries)
}

fn is_clock_family(name: &str) -> bool {
    name == "google-sans-clock" || name == "google-sans-flex-clock"
}

fn resolve_custom_family<'a>(
    name: &str,
    fonts: &'a ResolvedFontSet,
    preset: PixelPreset,
    replace_clock: bool,
) -> Option<&'a ResolvedFamily> {
    if is_clock_family(name) {
        return if replace_clock {
            fonts.lockscreen_clock.as_ref().or(fonts.sans_serif.as_ref())
        } else {
            None
        };
    }

    match preset {
        PixelPreset::KeepGoogleSans => None,
        PixelPreset::Hybrid => {
            if name.starts_with("google-sans-text") || name.starts_with("variable-body-") {
                fonts.sans_serif.as_ref()
            } else {
                None
            }
        }
        PixelPreset::ReplaceAll => {
            if name == "google-sans"
                || name == "google-sans-medium"
                || name == "google-sans-bold"
                || name.starts_with("google-sans-text")
                || name.starts_with("variable-")
            {
                fonts.sans_serif.as_ref()
            } else {
                None
            }
        }
    }
}

fn preferred_weight_for_named_family(name: &str) -> Option<u16> {
    match name {
        "google-sans-medium" | "google-sans-text-medium-italic" => Some(500),
        "google-sans-bold" | "google-sans-text-bold-italic" => Some(700),
        "google-sans-text-italic" => Some(400),
        _ => None,
    }
}

fn preferred_opsz_for_variable_family(name: &str) -> Option<f32> {
    if name.contains("display-large") {
        Some(57.0)
    } else if name.contains("display-medium") {
        Some(45.0)
    } else if name.contains("display-small") {
        Some(36.0)
    } else if name.contains("headline-large") {
        Some(32.0)
    } else if name.contains("headline-medium") {
        Some(28.0)
    } else if name.contains("headline-small") {
        Some(24.0)
    } else if name.contains("title-large") {
        Some(22.0)
    } else if name.contains("title-medium") {
        Some(16.0)
    } else if name.contains("title-small") || name.contains("label-large") {
        Some(14.0)
    } else if name.contains("label-medium") || name.contains("body-medium") {
        Some(12.0)
    } else if name.contains("label-small") || name.contains("body-small") {
        Some(11.0)
    } else if name.contains("body-large") {
        Some(16.0)
    } else {
        None
    }
}

fn write_single_style_family(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    fam: &ResolvedFamily,
    weight: u16,
    is_italic: bool,
    opsz: Option<f32>,
) -> Result<()> {
    match fam {
        ResolvedFamily::Variable {
            upright_file,
            italic_file,
            has_ital_axis,
            available_axes,
            fixed_axes,
        } => {
            let file = if is_italic {
                italic_file.as_deref().unwrap_or(upright_file.as_str())
            } else {
                upright_file.as_str()
            };
            let mut font_el = BytesStart::new("font");
            font_el.push_attribute(("weight", weight.to_string().as_str()));
            font_el.push_attribute(("style", if is_italic { "italic" } else { "normal" }));
            writer.write_event(Event::Start(font_el))?;
            writer.write_event(Event::Text(BytesText::new(file)))?;
            // Preserve stock XML weight attribute so Android matches bold/semibold entries,
            // applying any configured weight boost while clamping to 100..900.
            write_axis(writer, "wght", fam.effective_wght(weight.min(900)))?;
            if is_italic && *has_ital_axis && italic_file.is_none() {
                write_axis(writer, "ital", 1.0)?;
            }
            let supports_opsz = available_axes.contains("opsz");
            let user_pinned_opsz = fixed_axes.get("opsz").copied();
            if let Some(u_opsz) = user_pinned_opsz {
                if available_axes.is_empty() || supports_opsz {
                    write_axis(writer, "opsz", u_opsz)?;
                }
            } else if let Some(o) = opsz {
                if supports_opsz {
                    write_axis(writer, "opsz", o)?;
                }
            }
            for (tag, val) in fixed_axes {
                if tag == "wght" || tag == "ital" || tag == "opsz" {
                    continue;
                }
                if !available_axes.is_empty() && !available_axes.contains(tag) {
                    continue;
                }
                write_axis(writer, tag, *val)?;
            }
            writer.write_event(Event::End(BytesEnd::new("font")))?;
        }
        ResolvedFamily::Static { .. } => {
            if let Some(file) = fam.pick_static_face(weight, is_italic) {
                let mut font_el = BytesStart::new("font");
                font_el.push_attribute(("weight", weight.to_string().as_str()));
                font_el.push_attribute(("style", if is_italic { "italic" } else { "normal" }));
                writer.write_event(Event::Start(font_el))?;
                writer.write_event(Event::Text(BytesText::new(file)))?;
                writer.write_event(Event::End(BytesEnd::new("font")))?;
            }
        }
    }
    Ok(())
}

fn write_variable_pixel_family(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    fam: &ResolvedFamily,
    name: &str,
    opsz: Option<f32>,
    stock_entries: &[(u16, bool)],
) -> Result<()> {
    if !stock_entries.is_empty() {
        for &(w, is_italic) in stock_entries {
            write_single_style_family(writer, fam, w, is_italic, opsz)?;
        }
        return Ok(());
    }

    let is_emphasized = name.contains("emphasized");
    let weights = if is_emphasized {
        [500u16, 600, 700]
    } else {
        [400u16, 500, 700]
    };

    for &w in &weights {
        write_single_style_family(writer, fam, w, false, opsz)?;
    }
    Ok(())
}
