use crate::config::OneUiConfig;
use crate::xml::fallback::{patch_font_fallback_xml, FallbackPatchOptions};
use crate::xml::legacy::patch_legacy_fonts_xml;
use crate::xml::ResolvedFontSet;
use anyhow::Result;

/// Builds `FallbackPatchOptions` from Smart OneUI configuration.
/// In Smart OneUI Mode, `sans-serif`, `sec`, and `sec-no-flip` (`OneUISans-VF.ttf`) are
/// replaced cohesively, while `sec-num` / `sec-num-fixed` (`SECNum*-VF.ttf`) remain stock
/// unless explicitly opted in.
pub fn oneui_patch_options(cfg: &OneUiConfig) -> FallbackPatchOptions {
    FallbackPatchOptions {
        patch_oneui_sec: cfg.smart_oneui_mode,
        patch_oneui_sec_num: cfg.replace_sec_num,
    }
}

pub fn patch_oneui_fallback(
    xml: &str,
    fonts: &ResolvedFontSet,
    cfg: &OneUiConfig,
) -> Result<String> {
    patch_font_fallback_xml(xml, fonts, &oneui_patch_options(cfg))
}

pub fn patch_oneui_additional(
    xml: &str,
    fonts: &ResolvedFontSet,
    cfg: &OneUiConfig,
) -> Result<String> {
    if !cfg.patch_fonts_additional {
        return Ok(xml.to_string());
    }
    patch_font_fallback_xml(xml, fonts, &oneui_patch_options(cfg))
}

pub fn patch_oneui_legacy_fonts(
    xml: &str,
    fonts: &ResolvedFontSet,
    cfg: &OneUiConfig,
) -> Result<String> {
    patch_legacy_fonts_xml(xml, fonts, &oneui_patch_options(cfg))
}
