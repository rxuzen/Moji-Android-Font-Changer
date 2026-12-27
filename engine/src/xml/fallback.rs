use crate::xml::{
    attr_value, finalize_xml, skip_until_end, write_emoji_font, write_fallback_family_fonts,
    ResolvedFamily, ResolvedFontSet,
};
use anyhow::Result;
use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use std::io::Cursor;

#[derive(Debug, Clone, Default)]
pub struct FallbackPatchOptions {
    pub patch_oneui_sec: bool,
    pub patch_oneui_sec_num: bool,
}

/// Patches Android 15/16+ `/system/etc/font_fallback.xml` (and OneUI `fonts_additional.xml`).
/// Preserves every script/language fallback family and alias untouched, and appends an unnamed
/// fallback `<family>` referencing stock `Roboto-Regular.ttf` if `sans-serif` was replaced so
/// missing glyphs never render as tofu boxes.
pub fn patch_font_fallback_xml(
    xml: &str,
    fonts: &ResolvedFontSet,
    opts: &FallbackPatchOptions,
) -> Result<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let mut buf = Vec::new();
    let mut replaced_sans = false;
    let mut stock_fallback_inserted = false;
    let mut stock_sans_font: Option<StockFontInfo> = None;

    loop {
        buf.clear();
        let ev = reader.read_event_into(&mut buf)?.into_owned();
        match ev {
            Event::Start(ref e) if e.name().as_ref() == b"family" => {
                let name = attr_value(e, b"name");
                let lang = attr_value(e, b"lang");

                // Insert unnamed stock fallback right before the first `lang=` family if sans was replaced.
                if replaced_sans && !stock_fallback_inserted && lang.is_some() {
                    let info = stock_sans_font
                        .clone()
                        .unwrap_or_else(StockFontInfo::default_roboto);
                    write_stock_fallback(&mut writer, &info)?;
                    stock_fallback_inserted = true;
                }

                if lang.as_deref() == Some("und-Zsye") {
                    if let Some(ref emoji_file) = fonts.emoji {
                        let inner_info = capture_first_font_info(&mut reader, b"family", &mut buf)?;
                        writer.write_event(Event::Start(e.clone()))?;
                        writer.write_event(Event::Text(BytesText::new("\n    ")))?;
                        if inner_info.filename.eq_ignore_ascii_case("NotoColorEmojiFlags.ttf") {
                            write_emoji_font(&mut writer, &inner_info.filename)?;
                        } else {
                            write_emoji_font(&mut writer, emoji_file)?;
                        }
                        writer.write_event(Event::Text(BytesText::new("\n  ")))?;
                        writer.write_event(Event::End(BytesEnd::new("family")))?;
                        continue;
                    }
                }

                if let Some(ref fam_name) = name {
                    if let Some((target_fam, wdth, fixed_w)) =
                        resolve_target(fam_name, fonts, opts)
                    {
                        if fam_name == "sans-serif" {
                            replaced_sans = true;
                            stock_sans_font = Some(capture_first_font_info(&mut reader, b"family", &mut buf)?);
                        } else {
                            skip_until_end(&mut reader, b"family", &mut buf)?;
                        }
                        writer.write_event(Event::Start(e.clone()))?;
                        writer.write_event(Event::Text(BytesText::new("\n    ")))?;
                        write_fallback_family_fonts(&mut writer, target_fam, wdth, None, fixed_w)?;
                        writer.write_event(Event::Text(BytesText::new("\n  ")))?;
                        writer.write_event(Event::End(BytesEnd::new("family")))?;
                        continue;
                    }
                }

                writer.write_event(Event::Start(e.clone()))?;
            }
            Event::End(ref e) if e.name().as_ref() == b"familyset" => {
                if replaced_sans && !stock_fallback_inserted {
                    let info = stock_sans_font
                        .clone()
                        .unwrap_or_else(StockFontInfo::default_roboto);
                    write_stock_fallback(&mut writer, &info)?;
                }
                writer.write_event(Event::End(e.clone()))?;
            }
            Event::Eof => break,
            other => writer.write_event(other)?,
        }
    }

    finalize_xml(writer)
}

fn resolve_target<'a>(
    fam_name: &str,
    fonts: &'a ResolvedFontSet,
    opts: &FallbackPatchOptions,
) -> Option<(&'a ResolvedFamily, Option<f32>, Option<u16>)> {
    match fam_name {
        "sans-serif" | "roboto" | "roboto-flex" | "source-sans-pro" => {
            fonts.sans_serif.as_ref().map(|f| (f, None, None))
        }
        "sans-serif-condensed" => fonts
            .sans_serif_condensed
            .as_ref()
            .map(|f| (f, None, None))
            .or_else(|| fonts.sans_serif.as_ref().map(|f| (f, Some(75.0), None))),
        "serif" => fonts.serif.as_ref().map(|f| (f, None, None)),
        "monospace" => fonts.monospace.as_ref().map(|f| (f, None, None)),
        "serif-monospace" => fonts.serif_monospace.as_ref().map(|f| (f, None, None)),
        "sec" if opts.patch_oneui_sec => fonts.sans_serif.as_ref().map(|f| (f, None, None)),
        "sec-no-flip" if opts.patch_oneui_sec => {
            fonts.sans_serif.as_ref().map(|f| (f, None, Some(400)))
        }
        "sec-num" | "sec-num-fixed" if opts.patch_oneui_sec_num => fonts
            .oneui_sec_num
            .as_ref()
            .or(fonts.sans_serif.as_ref())
            .map(|f| (f, None, None)),
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct StockFontInfo {
    filename: String,
    supported_axes: Option<String>,
    weight: Option<String>,
    style: Option<String>,
}

impl StockFontInfo {
    fn default_roboto() -> Self {
        Self {
            filename: "Roboto-Regular.ttf".to_string(),
            supported_axes: Some("wght,ital".to_string()),
            weight: None,
            style: None,
        }
    }
}

fn capture_first_font_info(
    reader: &mut Reader<&[u8]>,
    end_tag: &[u8],
    buf: &mut Vec<u8>,
) -> Result<StockFontInfo> {
    let mut in_font = false;
    let mut found = String::new();
    let mut supported_axes = None;
    let mut weight = None;
    let mut style = None;

    loop {
        buf.clear();
        match reader.read_event_into(buf)? {
            Event::Start(ref e) if e.name().as_ref() == b"font" => {
                in_font = true;
                if found.is_empty() {
                    supported_axes = attr_value(e, b"supportedAxes");
                    weight = attr_value(e, b"weight");
                    style = attr_value(e, b"style");
                }
            }
            Event::Text(ref t) if in_font && found.is_empty() => {
                if let Ok(s) = t.unescape() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        found = trimmed.to_string();
                    }
                }
            }
            Event::End(ref e) if e.name().as_ref() == b"font" => in_font = false,
            Event::End(ref e) if e.name().as_ref() == end_tag => break,
            Event::Eof => break,
            _ => {}
        }
    }
    if found.is_empty() || found.starts_with("Moji_") {
        return Ok(StockFontInfo::default_roboto());
    }
    Ok(StockFontInfo {
        filename: found,
        supported_axes,
        weight,
        style,
    })
}

fn write_stock_fallback(writer: &mut Writer<Cursor<Vec<u8>>>, info: &StockFontInfo) -> Result<()> {
    writer.write_event(Event::Text(BytesText::new("\n  ")))?;
    writer.write_event(Event::Comment(BytesText::new(" Moji stock glyph fallback ")))?;
    writer.write_event(Event::Text(BytesText::new("\n  ")))?;
    writer.write_event(Event::Start(BytesStart::new("family")))?;
    writer.write_event(Event::Text(BytesText::new("\n    ")))?;
    let mut font_el = BytesStart::new("font");
    if let Some(ref sa) = info.supported_axes {
        font_el.push_attribute(("supportedAxes", sa.as_str()));
    } else {
        let w = info.weight.as_deref().unwrap_or("400");
        let st = info.style.as_deref().unwrap_or("normal");
        font_el.push_attribute(("weight", w));
        font_el.push_attribute(("style", st));
    }
    writer.write_event(Event::Start(font_el))?;
    writer.write_event(Event::Text(BytesText::new(&info.filename)))?;
    writer.write_event(Event::End(BytesEnd::new("font")))?;
    writer.write_event(Event::Text(BytesText::new("\n  ")))?;
    writer.write_event(Event::End(BytesEnd::new("family")))?;
    writer.write_event(Event::Text(BytesText::new("\n  ")))?;
    Ok(())
}
