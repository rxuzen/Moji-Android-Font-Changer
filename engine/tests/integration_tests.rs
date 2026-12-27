use font_engine::config::{Config, FontSlot, PixelPreset, CURRENT_SCHEMA_VERSION};
use font_engine::font::archive::{is_safe_archive_entry, load_font_sources};
use font_engine::font::inspect::{cfi_filename_hint, inspect_font_bytes};
use font_engine::font::metrics::{patch_vf_defaults, scale_line_height};
use font_engine::font::otl::freeze_otl_features;
use font_engine::font::sfnt::{f32_to_fixed, table_checksum, write_i16, write_i32, write_u16, write_u32, SfntFont};
use font_engine::font::ttc::build_ttc;
use font_engine::module_gen::{apply_to_module, export_flashable_zip};
use font_engine::xml::fallback::{patch_font_fallback_xml, FallbackPatchOptions};
use font_engine::xml::legacy::patch_legacy_fonts_xml;
use font_engine::xml::oneui::{patch_oneui_additional, patch_oneui_fallback, patch_oneui_legacy_fonts};
use font_engine::xml::pixel::patch_fonts_customization_xml;
use font_engine::xml::{ResolvedFamily, ResolvedFontSet};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use ttf_parser::{fonts_in_collection, Face, Tag};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

fn ref_xml(rel: &str) -> String {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel);
    fs::read_to_string(&base).unwrap_or_else(|e| panic!("Missing fixture {}: {e}", base.display()))
}

fn assert_well_formed_xml(xml: &str) {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    loop {
        buf.clear();
        match reader.read_event_into(&mut buf).expect("XML parse error") {
            Event::Start(e) => stack.push(String::from_utf8_lossy(e.name().as_ref()).into_owned()),
            Event::End(e) => {
                let end_name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                let open = stack.pop().expect("Unmatched XML end tag");
                assert_eq!(open, end_name, "Mismatched XML tags: <{open}> vs </{end_name}>");
            }
            Event::Eof => break,
            _ => {}
        }
    }
    assert!(stack.is_empty(), "Unclosed XML tags: {:?}", stack);
}

fn sample_font_set(variable: bool) -> ResolvedFontSet {
    if variable {
        let mut axes = BTreeMap::new();
        axes.insert("wdth".into(), 100.0);
        axes.insert("opsz".into(), 14.0);
        let sans_avail: BTreeSet<String> = ["wght", "ital", "wdth", "opsz"]
            .into_iter()
            .map(String::from)
            .collect();
        let wght_only: BTreeSet<String> = ["wght".to_string()].into_iter().collect();
        ResolvedFontSet {
            sans_serif: Some(ResolvedFamily::Variable {
                upright_file: "Moji_sans_serif_VF.ttf".into(),
                italic_file: None,
                has_ital_axis: true,
                available_axes: sans_avail,
                fixed_axes: axes,
            }),
            serif: Some(ResolvedFamily::Variable {
                upright_file: "Moji_serif_VF.ttf".into(),
                italic_file: Some("Moji_serif_Italic_VF.ttf".into()),
                has_ital_axis: false,
                available_axes: wght_only.clone(),
                fixed_axes: BTreeMap::new(),
            }),
            emoji: Some("NotoColorEmoji.ttf".into()),
            lockscreen_clock: Some(ResolvedFamily::Variable {
                upright_file: "Moji_lockscreen_clock_VF.ttf".into(),
                italic_file: None,
                has_ital_axis: false,
                available_axes: wght_only.clone(),
                fixed_axes: BTreeMap::new(),
            }),
            oneui_sec_num: Some(ResolvedFamily::Variable {
                upright_file: "Moji_oneui_sec_num_VF.ttf".into(),
                italic_file: None,
                has_ital_axis: false,
                available_axes: wght_only,
                fixed_axes: BTreeMap::new(),
            }),
            ..Default::default()
        }
    } else {
        let mut faces = BTreeMap::new();
        faces.insert((400, false), "Moji_sans_serif_400_Normal.ttf".into());
        faces.insert((700, false), "Moji_sans_serif_700_Normal.ttf".into());
        faces.insert((400, true), "Moji_sans_serif_400_Italic.ttf".into());
        ResolvedFontSet {
            sans_serif: Some(ResolvedFamily::Static { faces }),
            ..Default::default()
        }
    }
}

/// Builds a minimal valid SFNT TrueType font containing head, hhea, maxp, OS/2, name, post,
/// optional fvar, and optional GSUB v1.0/v1.1 tables for deterministic unit testing.
fn build_synthetic_sfnt(family: &str, with_fvar: bool, with_gsub_v11: bool, fixed_pitch: bool) -> Vec<u8> {
    let mut font = SfntFont {
        sfnt_version: 0x0001_0000,
        tables: BTreeMap::new(),
    };

    // head (54 bytes)
    let mut head = vec![0u8; 54];
    write_u16(&mut head, 0, 1); // major
    write_u16(&mut head, 18, 1000); // unitsPerEm
    write_u32(&mut head, 12, 0x5F0F_3CF5); // magicNumber
    font.set(*b"head", head);

    // hhea (36 bytes)
    let mut hhea = vec![0u8; 36];
    write_u16(&mut hhea, 0, 1);
    write_i16(&mut hhea, 4, 900); // ascender
    write_i16(&mut hhea, 6, -240); // descender
    write_i16(&mut hhea, 8, 50); // lineGap
    write_u16(&mut hhea, 34, 1); // numberOfHMetrics
    font.set(*b"hhea", hhea);

    // maxp v1.0 (32 bytes)
    let mut maxp = vec![0u8; 32];
    write_u32(&mut maxp, 0, 0x0001_0000);
    write_u16(&mut maxp, 4, 2); // numGlyphs
    font.set(*b"maxp", maxp);

    // OS/2 v4 (96 bytes)
    let mut os2 = vec![0u8; 96];
    write_u16(&mut os2, 0, 4); // version
    write_u16(&mut os2, 4, 700); // usWeightClass intentionally non-400 to test normalization
    write_u16(&mut os2, 6, 5); // usWidthClass normal
    write_i16(&mut os2, 68, 800); // sTypoAscender
    write_i16(&mut os2, 70, -200); // sTypoDescender
    write_i16(&mut os2, 72, 40); // sTypoLineGap
    write_u16(&mut os2, 74, 1000); // usWinAscent
    write_u16(&mut os2, 76, 250); // usWinDescent
    font.set(*b"OS/2", os2);

    // post v3.0 (32 bytes)
    let mut post = vec![0u8; 32];
    write_u32(&mut post, 0, 0x0003_0000);
    if fixed_pitch {
        write_u32(&mut post, 12, 1);
    }
    font.set(*b"post", post);

    // name table (platform 3, encoding 1, lang 0x0409 UTF-16BE)
    let family_utf16: Vec<u8> = family.encode_utf16().flat_map(|c| c.to_be_bytes()).collect();
    let sub_utf16: Vec<u8> = "Regular".encode_utf16().flat_map(|c| c.to_be_bytes()).collect();
    let str_off = 6 + 2 * 12;
    let mut name = vec![0u8; str_off + family_utf16.len() + sub_utf16.len()];
    write_u16(&mut name, 0, 0);
    write_u16(&mut name, 2, 2); // count
    write_u16(&mut name, 4, str_off as u16);
    // Record 0: family (id 1)
    write_u16(&mut name, 6, 3);
    write_u16(&mut name, 8, 1);
    write_u16(&mut name, 10, 0x0409);
    write_u16(&mut name, 12, 1);
    write_u16(&mut name, 14, family_utf16.len() as u16);
    write_u16(&mut name, 16, 0);
    // Record 1: subfamily (id 2)
    write_u16(&mut name, 18, 3);
    write_u16(&mut name, 20, 1);
    write_u16(&mut name, 22, 0x0409);
    write_u16(&mut name, 24, 2);
    write_u16(&mut name, 26, sub_utf16.len() as u16);
    write_u16(&mut name, 28, family_utf16.len() as u16);
    name[str_off..str_off + family_utf16.len()].copy_from_slice(&family_utf16);
    name[str_off + family_utf16.len()..].copy_from_slice(&sub_utf16);
    font.set(*b"name", name);

    if with_fvar {
        // fvar header(16) + 2 axes (wght, ital) * 20 bytes
        let mut fvar = vec![0u8; 56];
        write_u16(&mut fvar, 0, 1);
        write_u16(&mut fvar, 2, 0);
        write_u16(&mut fvar, 4, 16); // axesArrayOffset
        write_u16(&mut fvar, 6, 2);
        write_u16(&mut fvar, 8, 2); // axisCount
        write_u16(&mut fvar, 10, 20); // axisSize
        // wght axis: 100..900 default 500
        fvar[16..20].copy_from_slice(b"wght");
        write_i32(&mut fvar, 20, f32_to_fixed(100.0));
        write_i32(&mut fvar, 24, f32_to_fixed(500.0));
        write_i32(&mut fvar, 28, f32_to_fixed(900.0));
        // ital axis: 0..1 default 0
        fvar[36..40].copy_from_slice(b"ital");
        write_i32(&mut fvar, 40, f32_to_fixed(0.0));
        write_i32(&mut fvar, 44, f32_to_fixed(0.0));
        write_i32(&mut fvar, 48, f32_to_fixed(1.0));
        font.set(*b"fvar", fvar);
    }

    // GSUB table with script 'DFLT', features 'liga' (lookup 0) and 'tnum' (lookup 1)
    let hdr_len: usize = if with_gsub_v11 { 14 } else { 10 };
    let script_list: Vec<u8> = {
        // count=1, DFLT -> offset 8
        // Script: defaultLangSys=4, langSysCount=0
        // LangSys: lookupOrder=0, req=0xFFFF, featCount=2, indices=[0,1]
        let mut s = vec![0u8; 22];
        write_u16(&mut s, 0, 1);
        s[2..6].copy_from_slice(b"DFLT");
        write_u16(&mut s, 6, 8);
        write_u16(&mut s, 8, 4);
        write_u16(&mut s, 10, 0);
        write_u16(&mut s, 12, 0);
        write_u16(&mut s, 14, 0xFFFF);
        write_u16(&mut s, 16, 2);
        write_u16(&mut s, 18, 0);
        write_u16(&mut s, 20, 1);
        s
    };
    let feat_list: Vec<u8> = {
        // count=2: liga->14(lookup 0), tnum->20(lookup 1)
        let mut f = vec![0u8; 26];
        write_u16(&mut f, 0, 2);
        f[2..6].copy_from_slice(b"liga");
        write_u16(&mut f, 6, 14);
        f[8..12].copy_from_slice(b"tnum");
        write_u16(&mut f, 12, 20);
        // Feature 0: params=0, lookupCount=1, [0]
        write_u16(&mut f, 14, 0);
        write_u16(&mut f, 16, 1);
        write_u16(&mut f, 18, 0);
        // Feature 1: params=0, lookupCount=1, [1]
        write_u16(&mut f, 20, 0);
        write_u16(&mut f, 22, 1);
        write_u16(&mut f, 24, 1);
        f
    };
    let lookup_list = vec![0u8; 6]; // minimal placeholder (2 bytes count=0, padding)
    let fv_bytes: Vec<u8> = if with_gsub_v11 {
        // Minimal FeatureVariations table (v1.0, 0 records)
        let mut v = vec![0u8; 8];
        write_u16(&mut v, 0, 1);
        write_u16(&mut v, 2, 0);
        write_u32(&mut v, 4, 0);
        v
    } else {
        Vec::new()
    };

    let s_off = hdr_len;
    let f_off = s_off + script_list.len();
    let l_off = f_off + feat_list.len();
    let fv_off = l_off + lookup_list.len();
    let mut gsub = vec![0u8; fv_off + fv_bytes.len()];
    write_u16(&mut gsub, 0, 1);
    write_u16(&mut gsub, 2, if with_gsub_v11 { 1 } else { 0 });
    write_u16(&mut gsub, 4, s_off as u16);
    write_u16(&mut gsub, 6, f_off as u16);
    write_u16(&mut gsub, 8, l_off as u16);
    if with_gsub_v11 {
        write_u32(&mut gsub, 10, fv_off as u32);
    }
    gsub[s_off..f_off].copy_from_slice(&script_list);
    gsub[f_off..l_off].copy_from_slice(&feat_list);
    gsub[l_off..fv_off].copy_from_slice(&lookup_list);
    if !fv_bytes.is_empty() {
        gsub[fv_off..].copy_from_slice(&fv_bytes);
    }
    font.set(*b"GSUB", gsub);

    font.build().expect("SFNT build failed")
}

#[test]
fn test_aosp_font_fallback_xml_vf_and_supported_axes() {
    let raw = ref_xml("AOSP/font_fallback.xml");
    let patched = patch_font_fallback_xml(&raw, &sample_font_set(true), &FallbackPatchOptions::default()).unwrap();
    assert_well_formed_xml(&patched);
    assert!(patched.contains("Moji_sans_serif_VF.ttf"));
    assert!(patched.contains("supportedAxes=\"wght,ital\""));
    assert!(patched.contains("<axis tag=\"wdth\" stylevalue=\"100.0\"/>"));
    assert!(patched.contains("<axis tag=\"wdth\" stylevalue=\"75.0\"/>"));
    // Android 15/16 rule: supportedAxes must NEVER contain wdth or opsz
    assert!(!patched.contains("supportedAxes=\"wght,ital,wdth"));
    assert!(!patched.contains("supportedAxes=\"wdth"));
    // Stock fallback & script families preserved
    assert!(patched.contains("Roboto-Regular.ttf"));
    assert!(patched.contains("NotoNaskhArabic-Regular.ttf"));
    assert!(patched.contains("NotoSansDevanagari-VF.ttf"));
}

#[test]
fn test_aosp_fonts_xml_legacy_static_and_vf() {
    let raw = ref_xml("AOSP/fonts.xml");
    let patched_vf = patch_legacy_fonts_xml(&raw, &sample_font_set(true), &FallbackPatchOptions::default()).unwrap();
    assert_well_formed_xml(&patched_vf);
    assert!(patched_vf.contains("Moji_sans_serif_VF.ttf"));
    assert!(patched_vf.contains("<axis tag=\"wght\" stylevalue=\"900.0\"/>"));
    assert!(patched_vf.contains("NotoSerif-Regular.ttf") || patched_vf.contains("Moji_serif_VF.ttf"));

    let patched_st = patch_legacy_fonts_xml(&raw, &sample_font_set(false), &FallbackPatchOptions::default()).unwrap();
    assert_well_formed_xml(&patched_st);
    assert!(patched_st.contains("Moji_sans_serif_400_Normal.ttf"));
    assert!(patched_st.contains("Moji_sans_serif_700_Normal.ttf"));
    assert!(patched_st.contains("Moji_sans_serif_400_Italic.ttf"));
}

#[test]
fn test_aosp_fonts_customization_presets() {
    let raw = ref_xml("AOSP/fonts_customization.xml");
    let set = sample_font_set(true);

    let all = patch_fonts_customization_xml(&raw, &set, PixelPreset::ReplaceAll, true).unwrap();
    assert_well_formed_xml(&all);
    assert!(all.contains("Moji_sans_serif_VF.ttf"));
    assert!(all.contains("Moji_lockscreen_clock_VF.ttf"));
    assert!(all.contains("name=\"google-sans-flex\""));
    assert!(all.contains("name=\"variable-display-large\""));
    assert!(all.contains("name=\"variable-body-small-emphasized\""));
    // Verify emphasized family preserves stock bold/semibold weights (600, 900)
    let emph_start = all.find("name=\"variable-title-medium-emphasized\"").unwrap();
    let emph_end = emph_start + all[emph_start..].find("</family>").unwrap();
    let emph_block = &all[emph_start..emph_end];
    assert!(emph_block.contains("weight=\"600\""), "expected weight=600 in {emph_block}");
    assert!(emph_block.contains("weight=\"900\""), "expected weight=900 in {emph_block}");

    let hybrid = patch_fonts_customization_xml(&raw, &set, PixelPreset::Hybrid, false).unwrap();
    assert_well_formed_xml(&hybrid);
    assert!(hybrid.contains("GoogleSansFlex-Regular.ttf"));
    assert!(hybrid.contains("Moji_sans_serif_VF.ttf"));

    let keep = patch_fonts_customization_xml(&raw, &set, PixelPreset::KeepGoogleSans, false).unwrap();
    assert_eq!(keep, raw);
}

#[test]
fn test_oneui_smart_mode_and_sec_num_toggle() {
    let fb = ref_xml("ONEUI/font_fallback.xml");
    let add = ref_xml("ONEUI/fonts_additional.xml");
    let leg = ref_xml("ONEUI/fonts.xml");
    let set = sample_font_set(true);

    let mut cfg = Config::default();
    cfg.oneui.smart_oneui_mode = true;
    cfg.oneui.replace_sec_num = false;

    let fb_out = patch_oneui_fallback(&fb, &set, &cfg.oneui).unwrap();
    let add_out = patch_oneui_additional(&add, &set, &cfg.oneui).unwrap();
    let leg_out = patch_oneui_legacy_fonts(&leg, &set, &cfg.oneui).unwrap();

    assert_well_formed_xml(&fb_out);
    assert_well_formed_xml(&add_out);
    assert_well_formed_xml(&leg_out);

    // Smart OneUI replaces sec & sec-no-flip, leaves sec-num stock, preserves Samsung script fonts
    assert!(fb_out.contains("Moji_sans_serif_VF.ttf"));
    assert!(fb_out.contains("SECNum-VF.ttf"));
    assert!(fb_out.contains("SECNumFixed-VF.ttf"));
    assert!(fb_out.contains("SECNaskhArabic-Regular.ttf"));
    assert!(fb_out.contains("SamsungKhmerUI-Regular.ttf"));
    assert!(add_out.contains("Moji_sans_serif_VF.ttf"));

    // Opt-in sec-num replaces SECNum families too
    cfg.oneui.replace_sec_num = true;
    let fb_num = patch_oneui_fallback(&fb, &set, &cfg.oneui).unwrap();
    assert_well_formed_xml(&fb_num);
    assert!(fb_num.contains("Moji_oneui_sec_num_VF.ttf"));
    assert!(!fb_num.contains("SECNumFixed-VF.ttf"));
}

#[test]
fn test_sfnt_metrics_vf_defaults_otl_and_ttc() {
    let raw = build_synthetic_sfnt("MojiTestSans", true, true, false);
    let mut sfnt = SfntFont::parse(&raw).unwrap();

    assert!(scale_line_height(&mut sfnt, 1.25).unwrap());
    let mut overrides = BTreeMap::new();
    overrides.insert("wght".into(), 450.0);
    assert!(patch_vf_defaults(&mut sfnt, &overrides, true).unwrap());
    assert!(freeze_otl_features(&mut sfnt, &["tnum".into()]).unwrap());

    let rebuilt = sfnt.build().unwrap();
    // Exact OpenType whole-file checksum invariant
    assert_eq!(table_checksum(&rebuilt), 0xB1B0_AFBA);

    let face = Face::parse(&rebuilt, 0).unwrap();
    assert_eq!(face.ascender(), 1125);
    assert_eq!(face.descender(), -300);
    assert_eq!(face.weight().to_number(), 400);
    let wght_axis = face.variation_axes().into_iter().find(|a| a.tag == Tag::from_bytes(b"wght")).unwrap();
    assert!((wght_axis.def_value - 450.0).abs() < 0.01);
    // Verify `calt` feature was synthetically inserted and GSUB parses cleanly via ttf-parser
    let features: Vec<String> = face.tables().gsub.unwrap().features.into_iter().map(|f| f.tag.to_string()).collect();
    assert!(features.contains(&"calt".to_string()));
    assert!(features.contains(&"liga".to_string()));
    assert!(features.contains(&"tnum".to_string()));

    // TTC build test
    let raw2 = build_synthetic_sfnt("MojiTestMono", false, false, true);
    let ttc = build_ttc(&[rebuilt.clone(), raw2]).unwrap();
    assert_eq!(fonts_in_collection(&ttc), Some(2));
    assert_eq!(inspect_font_bytes(&ttc, "test.ttc", "test.ttc", None).unwrap().len(), 2);
}

#[test]
fn test_zip_inspection_google_fonts_duality_and_zip_slip_guard() {
    assert!(!is_safe_archive_entry("../evil.ttf"));
    assert!(!is_safe_archive_entry("/etc/passwd"));
    assert!(!is_safe_archive_entry("foo/../../bar.ttf"));
    assert!(is_safe_archive_entry("static/Inter-Regular.ttf"));

    let tmp_dir = std::env::temp_dir().join(format!("moji_zip_test_{}", std::process::id()));
    fs::create_dir_all(&tmp_dir).unwrap();
    let zip_path = tmp_dir.join("GoogleFontMock.zip");

    let vf_bytes = build_synthetic_sfnt("MockInter", true, false, false);
    let st_bytes = build_synthetic_sfnt("MockInter", false, false, false);
    {
        let file = File::create(&zip_path).unwrap();
        let mut w = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        w.start_file("MockInter[wght].ttf", opts).unwrap();
        w.write_all(&vf_bytes).unwrap();
        w.start_file("static/MockInter-Regular.ttf", opts).unwrap();
        w.write_all(&st_bytes).unwrap();
        w.start_file("__MACOSX/._MockInter[wght].ttf", opts).unwrap();
        w.write_all(b"garbage").unwrap();
        w.finish().unwrap();
    }

    let (loaded, _warnings) = load_font_sources(&[zip_path]).unwrap();
    assert_eq!(loaded.len(), 2); // __MACOSX ignored
    let preferred: Vec<_> = loaded.iter().filter(|l| l.is_preferred).collect();
    assert_eq!(preferred.len(), 1);
    assert!(preferred[0].metadata.is_variable);

    // CFI compatibility hints
    assert_eq!(cfi_filename_hint("ur.ttf").unwrap().slot, FontSlot::SansSerif);
    assert_eq!(cfi_filename_hint("ubl.ttf").unwrap().weight, 900);
    assert!(cfi_filename_hint("ssi.ttf").unwrap().italic);
    assert_eq!(cfi_filename_hint("mr.ttf").unwrap().slot, FontSlot::Monospace);
    assert_eq!(cfi_filename_hint("e.ttf").unwrap().slot, FontSlot::Emoji);

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_toml_non_destructive_migration() {
    let legacy = r#"
profile_name = "MyCustom"
[processing]
line_height = 1.15
[oneui]
replace_sec_num = true
"#;
    let (cfg, orig_ver) = Config::parse_and_migrate_str(legacy).unwrap();
    assert_eq!(orig_ver, 0);
    assert_eq!(cfg.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(cfg.profile_name, "MyCustom");
    assert!((cfg.processing.line_height - 1.15).abs() < 0.001);
    assert!(cfg.oneui.replace_sec_num);
    assert!(cfg.watchdog.enabled); // default filled safely

    // GMS Font Guard remains independently enabled even with KeepGoogleSans preset (cross-ROM)
    let mut g = Config::default();
    g.aosp.pixel_preset = PixelPreset::KeepGoogleSans;
    g.aosp.gms_font_guard = true;
    g.clamp();
    assert!(g.aosp.gms_font_guard);
}

#[test]
fn test_offline_apply_end_to_end() {
    let tmp = std::env::temp_dir().join(format!("moji_e2e_{}", std::process::id()));
    let sys_root = tmp.join("sysroot");
    let mod_dir = tmp.join("mod");
    let state_dir = tmp.join("state");
    fs::create_dir_all(sys_root.join("system/etc")).unwrap();
    fs::create_dir_all(sys_root.join("product/etc")).unwrap();

    fs::write(sys_root.join("system/etc/font_fallback.xml"), ref_xml("AOSP/font_fallback.xml")).unwrap();
    fs::write(sys_root.join("system/etc/fonts.xml"), ref_xml("AOSP/fonts.xml")).unwrap();
    fs::write(sys_root.join("product/etc/fonts_customization.xml"), ref_xml("AOSP/fonts_customization.xml")).unwrap();

    let src_font = tmp.join("CustomSans-VF.ttf");
    fs::write(&src_font, build_synthetic_sfnt("CustomSans", true, true, false)).unwrap();

    let mut cfg = Config::default();
    cfg.processing.line_height = 1.1;
    cfg.processing.otl_features = vec!["tnum".into()];

    let summary = apply_to_module(&cfg, &[PathBuf::from(&src_font)], &mod_dir, &sys_root, &state_dir, false).unwrap();
    assert!(!summary.deployed_fonts.is_empty());
    assert_eq!(summary.patched_xmls.len(), 3);
    assert!(mod_dir.join("system/etc/font_fallback.xml").is_file());
    assert!(mod_dir.join("system/etc/fonts.xml").is_file());
    assert!(mod_dir.join("system/product/etc/fonts_customization.xml").is_file());
    assert!(state_dir.join("preload.list").is_file());
    assert!(state_dir.join("watchdog.state").is_file());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_reapply_cleans_stale_overlays_and_respects_preset_change() {
    let tmp = std::env::temp_dir().join(format!("moji_stale_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let sys_root = tmp.join("sysroot");
    let mod_dir = tmp.join("mod");
    let state_dir = tmp.join("state");
    fs::create_dir_all(sys_root.join("system/etc")).unwrap();
    fs::create_dir_all(sys_root.join("product/etc")).unwrap();

    fs::write(sys_root.join("system/etc/font_fallback.xml"), ref_xml("AOSP/font_fallback.xml")).unwrap();
    fs::write(sys_root.join("system/etc/fonts.xml"), ref_xml("AOSP/fonts.xml")).unwrap();
    fs::write(sys_root.join("product/etc/fonts_customization.xml"), ref_xml("AOSP/fonts_customization.xml")).unwrap();

    let static_font = tmp.join("StaticRegular.ttf");
    let vf_font = tmp.join("CustomVF.ttf");
    fs::write(&static_font, build_synthetic_sfnt("StaticSans", false, false, false)).unwrap();
    fs::write(&vf_font, build_synthetic_sfnt("CustomVF", true, false, false)).unwrap();

    // First apply: static sans + ReplaceAll (creates static font + fonts_customization.xml)
    let mut cfg1 = Config::default();
    cfg1.aosp.pixel_preset = PixelPreset::ReplaceAll;
    apply_to_module(&cfg1, &[static_font], &mod_dir, &sys_root, &state_dir, false).unwrap();
    assert!(mod_dir.join("system/fonts/Moji_sans_serif_700_Normal.ttf").is_file());
    assert!(mod_dir.join("system/product/etc/fonts_customization.xml").is_file());

    // Second apply: VF sans + KeepGoogleSans (must wipe old static font AND old fonts_customization.xml)
    let mut cfg2 = Config::default();
    cfg2.aosp.pixel_preset = PixelPreset::KeepGoogleSans;
    apply_to_module(&cfg2, &[vf_font], &mod_dir, &sys_root, &state_dir, false).unwrap();
    assert!(mod_dir.join("system/fonts/Moji_sans_serif_VF.ttf").is_file());
    assert!(!mod_dir.join("system/fonts/Moji_sans_serif_700_Normal.ttf").exists());
    assert!(!mod_dir.join("system/product/etc/fonts_customization.xml").exists());
    assert!(!mod_dir.join("system/product").exists());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_gsub_feature_params_zeroed_and_feature_variations_remapped() {
    // Build a synthetic SFNT with GSUB v1.1 containing:
    // - feature 0: `liga` (lookup 0)
    // - feature 1: `ss01` (lookup 1) with a NON-ZERO featureParamsOffset (pointing to 4-byte StylisticSetParams)
    // - FeatureVariations with 1 record referencing feature index 1 (`ss01`)
    let base = build_synthetic_sfnt("OtlParamsTest", true, true, false);
    let mut sfnt = SfntFont::parse(&base).unwrap();

    let script_list: Vec<u8> = {
        let mut s = vec![0u8; 22];
        write_u16(&mut s, 0, 1);
        s[2..6].copy_from_slice(b"DFLT");
        write_u16(&mut s, 6, 8);
        write_u16(&mut s, 8, 4);
        write_u16(&mut s, 10, 0);
        write_u16(&mut s, 12, 0);
        write_u16(&mut s, 14, 0xFFFF);
        write_u16(&mut s, 16, 2);
        write_u16(&mut s, 18, 0);
        write_u16(&mut s, 20, 1);
        s
    };
    let feat_list: Vec<u8> = {
        // count=2: liga->14, ss01->20; ss01 has featureParamsOffset=6 (pointing to 4-byte params at offset 26)
        let mut f = vec![0u8; 30];
        write_u16(&mut f, 0, 2);
        f[2..6].copy_from_slice(b"liga");
        write_u16(&mut f, 6, 14);
        f[8..12].copy_from_slice(b"ss01");
        write_u16(&mut f, 12, 20);
        // Feature 0 (liga): params=0, lookupCount=1, [0]
        write_u16(&mut f, 14, 0);
        write_u16(&mut f, 16, 1);
        write_u16(&mut f, 18, 0);
        // Feature 1 (ss01): params=6 (non-zero!), lookupCount=1, [1]
        write_u16(&mut f, 20, 6);
        write_u16(&mut f, 22, 1);
        write_u16(&mut f, 24, 1);
        // StylisticSetParams (version=0, uiNameID=256)
        write_u16(&mut f, 26, 0);
        write_u16(&mut f, 28, 256);
        f
    };
    let lookup_list = vec![0u8; 6];
    // FeatureVariations: major=1, minor=0, recCount=1
    // Record 0: conditionSetOffset=0, featureTableSubstitutionOffset=16
    // FeatureTableSubstitution at 16: major=1, minor=0, subCount=1, [featureIndex=1, altFeatureOffset=0]
    let mut fv = vec![0u8; 28];
    write_u16(&mut fv, 0, 1);
    write_u16(&mut fv, 2, 0);
    write_u32(&mut fv, 4, 1);
    write_u32(&mut fv, 8, 0);
    write_u32(&mut fv, 12, 16);
    write_u16(&mut fv, 16, 1);
    write_u16(&mut fv, 18, 0);
    write_u16(&mut fv, 20, 1);
    write_u16(&mut fv, 22, 1); // original featureIndex = 1 (`ss01`)
    write_u32(&mut fv, 24, 0);

    // Deliberately place LookupList BEFORE FeatureList to verify non-standard section ordering
    let hdr_len = 14usize;
    let s_off = hdr_len;
    let l_off = s_off + script_list.len();
    let f_off = l_off + lookup_list.len();
    let fv_off = f_off + feat_list.len();
    let mut gsub = vec![0u8; fv_off + fv.len()];
    write_u16(&mut gsub, 0, 1);
    write_u16(&mut gsub, 2, 1);
    write_u16(&mut gsub, 4, s_off as u16);
    write_u16(&mut gsub, 6, f_off as u16);
    write_u16(&mut gsub, 8, l_off as u16);
    write_u32(&mut gsub, 10, fv_off as u32);
    gsub[s_off..l_off].copy_from_slice(&script_list);
    gsub[l_off..f_off].copy_from_slice(&lookup_list);
    gsub[f_off..fv_off].copy_from_slice(&feat_list);
    gsub[fv_off..].copy_from_slice(&fv);
    sfnt.set(*b"GSUB", gsub);

    assert!(freeze_otl_features(&mut sfnt, &["ss01".into()]).unwrap());
    let rebuilt = sfnt.build().unwrap();
    assert_eq!(table_checksum(&rebuilt), 0xB1B0_AFBA);

    // Parse via ttf-parser and verify `calt` inserted at index 0, shifting `ss01` to index 2
    let face = Face::parse(&rebuilt, 0).unwrap();
    let tags: Vec<String> = face
        .tables()
        .gsub
        .unwrap()
        .features
        .into_iter()
        .map(|f| f.tag.to_string())
        .collect();
    assert_eq!(tags, vec!["calt", "liga", "ss01"]);

    // Verify FeatureVariations remapped featureIndex 1 -> 2
    let rebuilt_sfnt = SfntFont::parse(&rebuilt).unwrap();
    let new_gsub = rebuilt_sfnt.get(b"GSUB").unwrap();
    let new_fv_off = u32::from_be_bytes([new_gsub[10], new_gsub[11], new_gsub[12], new_gsub[13]]) as usize;
    let remapped_idx = u16::from_be_bytes([new_gsub[new_fv_off + 22], new_gsub[new_fv_off + 23]]);
    assert_eq!(remapped_idx, 2, "expected FeatureVariations featureIndex remapped 1 -> 2");
}

#[test]
fn test_axis_aware_xml_weight_boost_and_static_stock_fallback() {
    // 1. Variable font with ONLY wght + opsz (NO wdth!) and weight boost +100 (wght=500)
    let mut fixed = BTreeMap::new();
    fixed.insert("wght".into(), 500.0);
    let avail: BTreeSet<String> = ["wght", "opsz"].into_iter().map(String::from).collect();
    let set = ResolvedFontSet {
        sans_serif: Some(ResolvedFamily::Variable {
            upright_file: "Moji_sans_serif_VF.ttf".into(),
            italic_file: None,
            has_ital_axis: false,
            available_axes: avail,
            fixed_axes: fixed,
        }),
        ..Default::default()
    };

    let aosp_fb = ref_xml("AOSP/font_fallback.xml");
    let fb_out = patch_font_fallback_xml(&aosp_fb, &set, &FallbackPatchOptions::default()).unwrap();
    assert_well_formed_xml(&fb_out);
    // Condensed family must NOT emit unsupported `wdth` axis for a font lacking `wdth`
    let cond_start = fb_out.find("name=\"sans-serif-condensed\"").unwrap();
    let cond_end = cond_start + fb_out[cond_start..].find("</family>").unwrap();
    assert!(!fb_out[cond_start..cond_end].contains("tag=\"wdth\""));

    // Pixel customization should emit automatic Pixel opsz (57.0 for display-large) AND boosted wght (500.0 for 400)
    let aosp_cust = ref_xml("AOSP/fonts_customization.xml");
    let cust_out = patch_fonts_customization_xml(&aosp_cust, &set, PixelPreset::ReplaceAll, false).unwrap();
    assert_well_formed_xml(&cust_out);
    let dl_start = cust_out.find("name=\"variable-display-large\"").unwrap();
    let dl_end = dl_start + cust_out[dl_start..].find("</family>").unwrap();
    let dl_block = &cust_out[dl_start..dl_end];
    assert!(dl_block.contains("<axis tag=\"opsz\" stylevalue=\"57.0\"/>"), "expected opsz=57.0 in {dl_block}");
    assert!(dl_block.contains("<axis tag=\"wght\" stylevalue=\"500.0\"/>"), "expected boosted wght=500.0 in {dl_block}");

    // 2. Stock fallback XML with static stock sans-serif must NOT get invalid supportedAxes="wght,ital"
    let static_stock_xml = r#"<?xml version="1.0" encoding="utf-8"?>
<familyset>
  <family name="sans-serif">
    <font weight="400" style="normal">Roboto-Regular.ttf</font>
  </family>
  <family lang="und-Arab">
    <font weight="400" style="normal">NotoNaskhArabic-Regular.ttf</font>
  </family>
</familyset>"#;
    let static_fb = patch_font_fallback_xml(static_stock_xml, &set, &FallbackPatchOptions::default()).unwrap();
    assert_well_formed_xml(&static_fb);
    let stock_pos = static_fb.find("Moji stock glyph fallback").unwrap();
    let stock_slice = &static_fb[stock_pos..stock_pos + 180];
    assert!(stock_slice.contains("weight=\"400\""));
    assert!(!stock_slice.contains("supportedAxes=\"wght,ital\""));
}

#[test]
fn test_export_flashable_zip_excludes_runtime_markers_and_keeps_webroot() {
    let tmp = std::env::temp_dir().join(format!("moji_export_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let tpl = tmp.join("template");
    let staged = tmp.join("staged");
    fs::create_dir_all(tpl.join("webroot")).unwrap();
    fs::create_dir_all(staged.join("system/fonts")).unwrap();

    fs::write(tpl.join("module.prop"), "id=font_engine\n").unwrap();
    fs::write(tpl.join("customize.sh"), "#!/system/bin/sh\n").unwrap();
    fs::write(tpl.join("disable"), "").unwrap();
    fs::write(tpl.join("module.log"), "secret runtime log\n").unwrap();
    fs::write(tpl.join("webroot/index.html"), "<html/>").unwrap();
    fs::write(staged.join("system/fonts/Moji_sans_serif_VF.ttf"), b"fakefont").unwrap();

    let out_zip = tmp.join("exported.zip");
    export_flashable_zip(&out_zip, &tpl, &staged, &Config::default()).unwrap();

    let mut z = ZipArchive::new(File::open(&out_zip).unwrap()).unwrap();
    let mut names = Vec::new();
    for i in 0..z.len() {
        names.push(z.by_index(i).unwrap().name().to_string());
    }
    assert!(names.contains(&"module.prop".to_string()));
    assert!(names.contains(&"default_config.toml".to_string()));
    assert!(names.contains(&"system/fonts/Moji_sans_serif_VF.ttf".to_string()));
    assert!(names.contains(&"webroot/index.html".to_string()));
    assert!(!names.contains(&"disable".to_string()));
    assert!(!names.contains(&"module.log".to_string()));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_oneui_offline_apply_end_to_end() {
    let tmp = std::env::temp_dir().join(format!("moji_oneui_e2e_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let sys_root = tmp.join("sysroot");
    let mod_dir = tmp.join("mod");
    let state_dir = tmp.join("state");
    fs::create_dir_all(sys_root.join("system/etc")).unwrap();

    fs::write(sys_root.join("system/etc/font_fallback.xml"), ref_xml("ONEUI/font_fallback.xml")).unwrap();
    fs::write(sys_root.join("system/etc/fonts.xml"), ref_xml("ONEUI/fonts.xml")).unwrap();
    fs::write(sys_root.join("system/etc/fonts_additional.xml"), ref_xml("ONEUI/fonts_additional.xml")).unwrap();

    let src_font = tmp.join("OneUiTest-VF.ttf");
    let emoji_font = tmp.join("CustomEmoji.ttf");
    fs::write(&src_font, build_synthetic_sfnt("OneUiTest", true, false, false)).unwrap();
    fs::write(&emoji_font, build_synthetic_sfnt("CustomEmoji", false, false, false)).unwrap();

    let cfg = Config::default();
    let summary = apply_to_module(&cfg, &[src_font, emoji_font], &mod_dir, &sys_root, &state_dir, false).unwrap();
    assert_eq!(summary.rom_family, font_engine::rom::RomFamily::OneUi);
    assert_eq!(summary.patched_xmls.len(), 3);
    assert!(mod_dir.join("system/fonts/OneUISans-VF.ttf").is_file());
    assert!(mod_dir.join("system/fonts/NotoColorEmoji.ttf").is_file());
    assert!(mod_dir.join("system/fonts/SamsungColorEmoji.ttf").is_file());
    assert!(mod_dir.join("system/etc/fonts_additional.xml").is_file());
    let fb_patched = fs::read_to_string(mod_dir.join("system/etc/font_fallback.xml")).unwrap();
    assert!(fb_patched.contains("NotoColorEmojiFlags.ttf"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_moji_role_folders_and_explicit_slot_sources() {
    let tmp = std::env::temp_dir().join(format!("moji_role_folders_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let moji = tmp.join("Moji");
    fs::create_dir_all(moji.join("Sans")).unwrap();
    fs::create_dir_all(moji.join("Serif")).unwrap();
    fs::create_dir_all(moji.join("Mono")).unwrap();
    fs::create_dir_all(moji.join("Backup")).unwrap();

    // Put a generic sans-named font inside Serif/ and Mono/ to prove folder role overrides metadata.
    fs::write(moji.join("Sans/MainA.ttf"), build_synthetic_sfnt("Alpha", true, false, false)).unwrap();
    fs::write(moji.join("Serif/EditorialB.ttf"), build_synthetic_sfnt("Beta", true, false, false)).unwrap();
    fs::write(moji.join("Mono/CodeC.ttf"), build_synthetic_sfnt("Gamma", true, false, false)).unwrap();
    fs::write(moji.join("Backup/Ignored.ttf"), build_synthetic_sfnt("Ignored", true, false, false)).unwrap();

    let (loaded, _warnings) = load_font_sources(std::slice::from_ref(&moji)).unwrap();
    assert!(loaded.iter().any(|l| l.metadata.family_name == "Alpha" && l.metadata.recommended_slot == FontSlot::SansSerif));
    assert!(loaded.iter().any(|l| l.metadata.family_name == "Beta" && l.metadata.recommended_slot == FontSlot::Serif));
    assert!(loaded.iter().any(|l| l.metadata.family_name == "Gamma" && l.metadata.recommended_slot == FontSlot::Monospace));
    assert!(!loaded.iter().any(|l| l.metadata.family_name == "Ignored"));

    // Also test explicit per-slot `source` in Config::apply_to_module.
    let sys_root = tmp.join("sysroot");
    let mod_dir = tmp.join("mod");
    let state_dir = tmp.join("state");
    fs::create_dir_all(sys_root.join("system/etc")).unwrap();
    fs::write(sys_root.join("system/etc/font_fallback.xml"), ref_xml("AOSP/font_fallback.xml")).unwrap();
    fs::write(sys_root.join("system/etc/fonts.xml"), ref_xml("AOSP/fonts.xml")).unwrap();

    let mut cfg = Config::default();
    cfg.families.sans_serif.enabled = true;
    cfg.families.sans_serif.source = Some(moji.join("Sans").to_string_lossy().into_owned());
    cfg.families.serif.enabled = true;
    cfg.families.serif.source = Some(moji.join("Serif/EditorialB.ttf").to_string_lossy().into_owned());
    cfg.families.monospace.enabled = true;
    cfg.families.monospace.source = Some(moji.join("Mono").to_string_lossy().into_owned());

    let summary = apply_to_module(&cfg, &[], &mod_dir, &sys_root, &state_dir, false).unwrap();
    assert!(summary.deployed_fonts.contains(&"Moji_sans_serif_VF.ttf".to_string()));
    assert!(summary.deployed_fonts.contains(&"Moji_serif_VF.ttf".to_string()));
    assert!(summary.deployed_fonts.contains(&"Moji_monospace_VF.ttf".to_string()));

    let _ = fs::remove_dir_all(&tmp);
}
