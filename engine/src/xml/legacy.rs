use crate::xml::fallback::FallbackPatchOptions;
use crate::xml::{
    attr_value, finalize_xml, skip_until_end, write_emoji_font, write_legacy_family_fonts,
    ResolvedFamily, ResolvedFontSet,
};
use anyhow::Result;
use quick_xml::events::{BytesEnd, BytesText, Event};
use quick_xml::{Reader, Writer};
use std::io::Cursor;

/// Patches legacy `/system/etc/fonts.xml` (`<familyset version="23">`) simultaneously for
/// API 29-34 devices and third-party apps that still parse `fonts.xml` on Android 15/16+.
pub fn patch_legacy_fonts_xml(
    xml: &str,
    fonts: &ResolvedFontSet,
    opts: &FallbackPatchOptions,
) -> Result<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let ev = reader.read_event_into(&mut buf)?.into_owned();
        match ev {
            Event::Start(ref e) if e.name().as_ref() == b"family" => {
                let name = attr_value(e, b"name");
                let lang = attr_value(e, b"lang");

                if lang.as_deref() == Some("und-Zsye") {
                    if let Some(ref emoji_file) = fonts.emoji {
                        let orig_file = capture_first_font_name(&mut reader, b"family", &mut buf)?;
                        writer.write_event(Event::Start(e.clone()))?;
                        writer.write_event(Event::Text(BytesText::new("\n    ")))?;
                        if orig_file.eq_ignore_ascii_case("NotoColorEmojiFlags.ttf") {
                            write_emoji_font(&mut writer, &orig_file)?;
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
                        resolve_legacy_target(fam_name, fonts, opts)
                    {
                        skip_until_end(&mut reader, b"family", &mut buf)?;
                        writer.write_event(Event::Start(e.clone()))?;
                        writer.write_event(Event::Text(BytesText::new("\n    ")))?;
                        write_legacy_family_fonts(&mut writer, target_fam, wdth, fixed_w)?;
                        writer.write_event(Event::Text(BytesText::new("\n  ")))?;
                        writer.write_event(Event::End(BytesEnd::new("family")))?;
                        continue;
                    }
                }

                writer.write_event(Event::Start(e.clone()))?;
            }
            Event::Eof => break,
            other => writer.write_event(other)?,
        }
    }

    finalize_xml(writer)
}

fn resolve_legacy_target<'a>(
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

fn capture_first_font_name(
    reader: &mut Reader<&[u8]>,
    end_tag: &[u8],
    buf: &mut Vec<u8>,
) -> Result<String> {
    let mut in_font = false;
    let mut found = String::new();
    loop {
        buf.clear();
        match reader.read_event_into(buf)? {
            Event::Start(ref e) if e.name().as_ref() == b"font" => in_font = true,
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
    Ok(found)
}
