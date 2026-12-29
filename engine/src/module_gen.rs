use crate::config::{
    Config, FamilyConfig, FontSlot, PixelPreset, CANONICAL_PRELOAD_LIST,
    CANONICAL_WATCHDOG_STATE,
};
use crate::font::archive::{load_font_sources, select_static_faces, snap_weight, LoadedFont};
use crate::font::metrics::{patch_vf_defaults, scale_line_height};
use crate::font::otl::freeze_otl_features;
use crate::font::sfnt::SfntFont;
use crate::font::ttc::build_ttc;
use crate::rom::{RomEnvironment, RomFamily, RootManager};
use crate::xml::fallback::{patch_font_fallback_xml, FallbackPatchOptions};
use crate::xml::legacy::patch_legacy_fonts_xml;
use crate::xml::oneui::{patch_oneui_additional, patch_oneui_fallback, patch_oneui_legacy_fonts};
use crate::xml::pixel::patch_fonts_customization_xml;
use crate::xml::{ResolvedFamily, ResolvedFontSet};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplySummary {
    pub profile_name: String,
    pub rom_family: RomFamily,
    pub module_dir: String,
    pub deployed_fonts: Vec<String>,
    pub patched_xmls: Vec<String>,
    pub preload_paths: Vec<String>,
    pub warnings: Vec<String>,
}

/// Applies `cfg` and font sources into `module_dir`, reading stock XMLs from `system_root`.
pub fn apply_to_module(
    cfg: &Config,
    source_paths: &[PathBuf],
    module_dir: &Path,
    system_root: &Path,
    state_dir: &Path,
    probe_props: bool,
) -> Result<ApplySummary> {
    let mut cfg = cfg.clone();
    cfg.clamp();

    let env = RomEnvironment::detect(system_root, probe_props);
    let mut warnings = Vec::new();

    let (loaded_sources, src_warnings) = if source_paths.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        load_font_sources(source_paths)?
    };
    warnings.extend(src_warnings);

    // KSU/APatch metamodules require top-level product/; Magisk magic-mounts system/product/.
    let use_top_level_product = uses_top_level_product_partition(&env, probe_props);
    let sys_fonts_dir = module_dir.join("system/fonts");
    let sys_etc_dir = module_dir.join("system/etc");

    clean_stale_overlays(module_dir);

    let (prd_fonts_dir, prd_etc_dir) = if use_top_level_product {
        (module_dir.join("product/fonts"), module_dir.join("product/etc"))
    } else {
        (
            module_dir.join("system/product/fonts"),
            module_dir.join("system/product/etc"),
        )
    };

    fs::create_dir_all(&sys_fonts_dir)?;
    fs::create_dir_all(&sys_etc_dir)?;

    let mut preload_paths: BTreeSet<String> = BTreeSet::new();
    let mut deployed_fonts: Vec<String> = Vec::new();
    let mut resolved = ResolvedFontSet::default();
    let mut spoof_inputs: Vec<Vec<u8>> = Vec::new();

    let slots = [
        FontSlot::SansSerif,
        FontSlot::SansSerifCondensed,
        FontSlot::Serif,
        FontSlot::Monospace,
        FontSlot::SerifMonospace,
        FontSlot::Emoji,
        FontSlot::LockscreenClock,
        FontSlot::OneUiSecNum,
    ];

    for slot in slots {
        let fam_cfg = cfg.families.get(slot);
        let should_process = match slot {
            FontSlot::LockscreenClock => cfg.aosp.replace_lockscreen_clock || fam_cfg.enabled,
            FontSlot::OneUiSecNum => cfg.oneui.replace_sec_num || fam_cfg.enabled,
            _ => fam_cfg.enabled,
        };
        if !should_process {
            continue;
        }

        let is_clock_or_secnum = matches!(slot, FontSlot::LockscreenClock | FontSlot::OneUiSecNum);
        let mut slot_otl: Vec<String> = cfg.processing.otl_features.clone();
        slot_otl.extend(fam_cfg.otl_features.iter().cloned());
        if ((slot == FontSlot::OneUiSecNum && cfg.oneui.auto_tnum_sec_num)
            || slot == FontSlot::LockscreenClock)
            && !slot_otl.iter().any(|t| t == "tnum")
        {
            slot_otl.push("tnum".to_string());
        }
        let line_height = fam_cfg.line_height.unwrap_or(cfg.processing.line_height);
        let mut axis_overrides = cfg.processing.vf_default_axes.clone();
        for (k, v) in &fam_cfg.axis_overrides {
            axis_overrides.insert(k.clone(), *v);
        }

        let target_dir = if slot == FontSlot::LockscreenClock {
            fs::create_dir_all(&prd_fonts_dir)?;
            &prd_fonts_dir
        } else {
            &sys_fonts_dir
        };
        let android_prefix = if slot == FontSlot::LockscreenClock {
            "/product/fonts"
        } else {
            "/system/fonts"
        };

        if slot == FontSlot::Emoji {
            if let Some(emoji_bytes) = resolve_emoji_bytes(fam_cfg, &loaded_sources)? {
                let fname = "NotoColorEmoji.ttf";
                fs::write(target_dir.join(fname), &emoji_bytes)?;
                deployed_fonts.push(fname.to_string());
                preload_paths.insert(format!("{android_prefix}/{fname}"));
                if env.rom_family == RomFamily::OneUi {
                    let sec_emoji = "SamsungColorEmoji.ttf";
                    fs::write(target_dir.join(sec_emoji), &emoji_bytes)?;
                    deployed_fonts.push(sec_emoji.to_string());
                    preload_paths.insert(format!("{android_prefix}/{sec_emoji}"));
                }
                resolved.emoji = Some(fname.to_string());
            }
            continue;
        }

        let resolved_fam = if fam_cfg.has_sources() {
            deploy_explicit_family(
                slot,
                fam_cfg,
                &loaded_sources,
                target_dir,
                android_prefix,
                &cfg,
                line_height,
                &axis_overrides,
                &slot_otl,
                &mut deployed_fonts,
                &mut preload_paths,
                &mut spoof_inputs,
                &mut warnings,
            )?
        } else if !is_clock_or_secnum {
            deploy_auto_detected_family(
                slot,
                &loaded_sources,
                target_dir,
                android_prefix,
                &cfg,
                line_height,
                &axis_overrides,
                &slot_otl,
                &mut deployed_fonts,
                &mut preload_paths,
                &mut spoof_inputs,
                &mut warnings,
            )?
        } else {
            None
        };

        if let Some(rf) = resolved_fam {
            match slot {
                FontSlot::SansSerif => resolved.sans_serif = Some(rf),
                FontSlot::SansSerifCondensed => resolved.sans_serif_condensed = Some(rf),
                FontSlot::Serif => resolved.serif = Some(rf),
                FontSlot::Monospace => resolved.monospace = Some(rf),
                FontSlot::SerifMonospace => resolved.serif_monospace = Some(rf),
                FontSlot::LockscreenClock => resolved.lockscreen_clock = Some(rf),
                FontSlot::OneUiSecNum => resolved.oneui_sec_num = Some(rf),
                FontSlot::Emoji => {}
            }
        }
    }

    // Copy OneUISans-VF.ttf for OneUI apps referencing it directly.
    if env.rom_family == RomFamily::OneUi && cfg.oneui.smart_oneui_mode {
        if let Some(ref sans) = resolved.sans_serif {
            if let Some(primary) = sans.primary_file() {
                let src = sys_fonts_dir.join(primary);
                let dst = sys_fonts_dir.join("OneUISans-VF.ttf");
                if src.is_file() && primary != "OneUISans-VF.ttf" {
                    fs::copy(&src, &dst)?;
                    deployed_fonts.push("OneUISans-VF.ttf".to_string());
                    preload_paths.insert("/system/fonts/OneUISans-VF.ttf".to_string());
                }
            }
        }
    }

    if cfg.processing.ttc_spoof && !spoof_inputs.is_empty() {
        match build_ttc(&spoof_inputs) {
            Ok(ttc_bytes) => {
                let name = "MojiSpoof.ttc";
                fs::write(sys_fonts_dir.join(name), ttc_bytes)?;
                deployed_fonts.push(name.to_string());
                preload_paths.insert(format!("/system/fonts/{name}"));
            }
            Err(e) => warnings.push(format!("TTC spoof skipped: {e}")),
        }
    }

    if env.rom_family == RomFamily::Pixel
        && cfg.aosp.replace_lockscreen_clock
    {
        if let Some(clock_src_name) = resolved
            .lockscreen_clock
            .as_ref()
            .or(resolved.sans_serif.as_ref())
            .and_then(|f| f.primary_file())
        {
            let src = if prd_fonts_dir.join(clock_src_name).is_file() {
                prd_fonts_dir.join(clock_src_name)
            } else {
                sys_fonts_dir.join(clock_src_name)
            };
            if src.is_file() {
                fs::create_dir_all(&prd_fonts_dir)?;
                for target_clock in ["GoogleSansClock-Regular.ttf", "GoogleSansFlexClock-Regular.ttf"] {
                    let dst = prd_fonts_dir.join(target_clock);
                    if src != dst {
                        fs::copy(&src, &dst)?;
                    }
                    preload_paths.insert(format!("/product/fonts/{target_clock}"));
                }
            }
        }
    }

    let mut patched_xmls = Vec::new();
    let is_oneui = env.rom_family == RomFamily::OneUi;

    if cfg.aosp.patch_font_fallback_xml {
        if let Some(ref fb_path) = env.font_fallback_xml {
            let raw = read_clean_stock_xml(fb_path, state_dir, "font_fallback.xml")?;
            let out = if is_oneui {
                patch_oneui_fallback(&raw, &resolved, &cfg.oneui)?
            } else {
                patch_font_fallback_xml(&raw, &resolved, &FallbackPatchOptions::default())?
            };
            let dst = sys_etc_dir.join("font_fallback.xml");
            fs::write(&dst, out.as_bytes())?;
            patched_xmls.push(dst.to_string_lossy().into_owned());
        }
    }

    if cfg.aosp.patch_fonts_xml {
        if let Some(ref f_path) = env.fonts_xml {
            let raw = read_clean_stock_xml(f_path, state_dir, "fonts.xml")?;
            let out = if is_oneui {
                patch_oneui_legacy_fonts(&raw, &resolved, &cfg.oneui)?
            } else {
                patch_legacy_fonts_xml(&raw, &resolved, &FallbackPatchOptions::default())?
            };
            let dst = sys_etc_dir.join("fonts.xml");
            fs::write(&dst, out.as_bytes())?;
            patched_xmls.push(dst.to_string_lossy().into_owned());
        }
    }

    if is_oneui && cfg.oneui.patch_fonts_additional {
        if let Some(ref add_path) = env.fonts_additional_xml {
            let raw = read_clean_stock_xml(add_path, state_dir, "fonts_additional.xml")?;
            let out = patch_oneui_additional(&raw, &resolved, &cfg.oneui)?;
            let dst = sys_etc_dir.join("fonts_additional.xml");
            fs::write(&dst, out.as_bytes())?;
            patched_xmls.push(dst.to_string_lossy().into_owned());
        }
    }

    if !is_oneui
        && (cfg.aosp.pixel_preset != PixelPreset::KeepGoogleSans
            || cfg.aosp.replace_lockscreen_clock)
    {
        if let Some(ref cust_path) = env.fonts_customization_xml {
            let raw = read_clean_stock_xml(cust_path, state_dir, "fonts_customization.xml")?;
            let out = patch_fonts_customization_xml(
                &raw,
                &resolved,
                cfg.aosp.pixel_preset,
                cfg.aosp.replace_lockscreen_clock,
            )?;
            // FontCustomizationParser resolves filenames relative to /product/fonts/.
            fs::create_dir_all(&prd_fonts_dir)?;
            for fam in [resolved.sans_serif.as_ref(), resolved.lockscreen_clock.as_ref()]
                .into_iter()
                .flatten()
            {
                for fname in family_filenames(fam) {
                    let src = sys_fonts_dir.join(&fname);
                    let dst = prd_fonts_dir.join(&fname);
                    if src.is_file() && src != dst {
                        fs::copy(&src, &dst)?;
                        preload_paths.insert(format!("/product/fonts/{fname}"));
                    }
                }
            }
            fs::create_dir_all(&prd_etc_dir)?;
            let dst = prd_etc_dir.join("fonts_customization.xml");
            fs::write(&dst, out.as_bytes())?;
            patched_xmls.push(dst.to_string_lossy().into_owned());
        }
    }

    fs::create_dir_all(state_dir)?;
    let preload_vec: Vec<String> = preload_paths.into_iter().collect();
    let preload_path = if state_dir == Path::new(crate::config::CANONICAL_STATE_DIR) {
        PathBuf::from(CANONICAL_PRELOAD_LIST)
    } else {
        state_dir.join("preload.list")
    };
    let mut preload_text = preload_vec.join("\n");
    if !preload_text.is_empty() {
        preload_text.push('\n');
    }
    fs::write(&preload_path, preload_text.as_bytes())?;

    let ws_path = if state_dir == Path::new(crate::config::CANONICAL_STATE_DIR) {
        PathBuf::from(CANONICAL_WATCHDOG_STATE)
    } else {
        state_dir.join("watchdog.state")
    };
    if !ws_path.exists() {
        fs::write(&ws_path, cfg.render_watchdog_state(0, 0, 0).as_bytes())?;
    }

    // Persist GMS guard preference so service.sh avoids parsing TOML.
    let gms_flag = if cfg.aosp.gms_font_guard { "1\n" } else { "0\n" };
    fs::write(state_dir.join("gms_guard.enabled"), gms_flag.as_bytes())?;

    let emoji_flag = if resolved.emoji.is_some() { "1\n" } else { "0\n" };
    fs::write(state_dir.join("custom_emoji.enabled"), emoji_flag.as_bytes())?;

    prune_empty_dir(&prd_fonts_dir);
    prune_empty_dir(&prd_etc_dir);
    prune_empty_dir(&module_dir.join("product"));
    prune_empty_dir(&module_dir.join("system/product"));

    // Enforce 0755/0644 regardless of caller umask (WebUI can run under 077).
    normalize_overlay_permissions(module_dir, &mut warnings);

    if probe_props {
        apply_selinux_contexts(module_dir, system_root, &mut warnings);
        sync_meta_overlayfs(module_dir, system_root, &mut warnings);
    }

    Ok(ApplySummary {
        profile_name: cfg.profile_name,
        rom_family: env.rom_family,
        module_dir: module_dir.to_string_lossy().into_owned(),
        deployed_fonts,
        patched_xmls,
        preload_paths: preload_vec,
        warnings,
    })
}

fn read_clean_stock_xml(live_path: impl AsRef<Path>, state_dir: &Path, cache_name: &str) -> Result<String> {
    let live_path = live_path.as_ref();
    let cache_dir = state_dir.join("backup/stock_xml");
    let cached_path = cache_dir.join(cache_name);
    if cached_path.is_file() {
        if let Ok(cached) = fs::read_to_string(&cached_path) {
            if !cached.contains("Moji_") && !cached.contains("Moji stock glyph fallback") {
                return Ok(cached);
            }
        }
    }
    let live = fs::read_to_string(live_path)
        .with_context(|| format!("Failed reading {}", live_path.display()))?;
    if !live.contains("Moji_")
        && !live.contains("Moji stock glyph fallback")
        && fs::create_dir_all(&cache_dir).is_ok()
    {
        let _ = fs::write(&cached_path, live.as_bytes());
    }
    Ok(live)
}

fn clean_stale_overlays(module_dir: &Path) {
    for rel in [
        "system/fonts",
        "system/etc",
        "system/product",
        "product/fonts",
        "product/etc",
        "product",
    ] {
        let p = module_dir.join(rel);
        if p.exists() {
            let _ = fs::remove_dir_all(&p);
        }
    }
}

fn prune_empty_dir(dir: &Path) {
    if let Ok(mut entries) = fs::read_dir(dir) {
        if entries.next().is_none() {
            let _ = fs::remove_dir(dir);
        }
    }
}

fn uses_top_level_product_partition(env: &RomEnvironment, probe_props: bool) -> bool {
    if !probe_props {
        return false;
    }
    (env.metamodule_present && env.root_manager != RootManager::Magisk)
        || Path::new("/data/adb/metamodule/mnt").is_dir()
        || Path::new("/data/adb/modules/meta-overlayfs/mnt").is_dir()
}

fn family_filenames(fam: &ResolvedFamily) -> Vec<String> {
    match fam {
        ResolvedFamily::Variable {
            upright_file,
            italic_file,
            ..
        } => {
            let mut out = vec![upright_file.clone()];
            if let Some(it) = italic_file {
                if it != upright_file {
                    out.push(it.clone());
                }
            }
            out
        }
        ResolvedFamily::Static { faces } => {
            let set: BTreeSet<String> = faces.values().cloned().collect();
            set.into_iter().collect()
        }
    }
}

#[cfg(unix)]
fn normalize_overlay_permissions(module_dir: &Path, warnings: &mut Vec<String>) {
    for part in ["system", "product", "vendor", "system_ext"] {
        let root = module_dir.join(part);
        if root.is_dir() {
            normalize_tree(&root, warnings);
        }
    }
}

#[cfg(unix)]
fn normalize_tree(path: &Path, warnings: &mut Vec<String>) {
    use std::os::unix::fs::{lchown, PermissionsExt};

    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) => {
            warnings.push(format!("permission fix: stat {} failed: {e}", path.display()));
            return;
        }
    };
    if meta.file_type().is_symlink() {
        return;
    }
    let mode = if meta.is_dir() { 0o755 } else { 0o644 };
    if let Err(e) = fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
        warnings.push(format!("permission fix: chmod {} failed: {e}", path.display()));
    }
    let _ = lchown(path, Some(0), Some(0));
    if meta.is_dir() {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                normalize_tree(&entry.path(), warnings);
            }
        }
    }
}

#[cfg(not(unix))]
fn normalize_overlay_permissions(_module_dir: &Path, _warnings: &mut Vec<String>) {}

#[cfg(unix)]
fn read_selinux_context(path: &Path) -> Option<String> {
    use std::process::Command;

    if !path.exists() {
        return None;
    }
    let out = Command::new("ls").arg("-Z").arg(path).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let token = text.split_whitespace().next()?;
    if token.starts_with("u:object_r:") && token.contains(":s0") {
        Some(token.to_string())
    } else {
        None
    }
}

#[cfg(unix)]
fn apply_selinux_contexts(module_dir: &Path, system_root: &Path, warnings: &mut Vec<String>) {
    use std::process::Command;

    for part in ["system", "product"] {
        let part_dir = module_dir.join(part);
        if !part_dir.is_dir() {
            continue;
        }
        let res = Command::new("chcon")
            .args(["-R", "u:object_r:system_file:s0"])
            .arg(&part_dir)
            .status();
        if let Err(e) = res {
            warnings.push(format!("SELinux label warning ({part}/): {e}"));
        }
    }

    let fb_dst = module_dir.join("system/etc/font_fallback.xml");
    if fb_dst.is_file() {
        let fb_ref = system_root.join("system/etc/font_fallback.xml");
        let ctx = read_selinux_context(&fb_ref)
            .unwrap_or_else(|| "u:object_r:system_font_fallback_file:s0".to_string());
        let _ = Command::new("chcon").arg(&ctx).arg(&fb_dst).status();
    }

    for cust_rel in [
        "product/etc/fonts_customization.xml",
        "system/product/etc/fonts_customization.xml",
    ] {
        let cust_dst = module_dir.join(cust_rel);
        if cust_dst.is_file() {
            let cust_ref = system_root.join("product/etc/fonts_customization.xml");
            let ctx = read_selinux_context(&cust_ref)
                .unwrap_or_else(|| "u:object_r:system_file:s0".to_string());
            let _ = Command::new("chcon").arg(&ctx).arg(&cust_dst).status();
        }
    }
}

#[cfg(not(unix))]
fn apply_selinux_contexts(_module_dir: &Path, _system_root: &Path, _warnings: &mut Vec<String>) {}

#[cfg(unix)]
fn sync_meta_overlayfs(module_dir: &Path, system_root: &Path, warnings: &mut Vec<String>) {
    use std::process::Command;

    let meta_mnt = if Path::new("/data/adb/metamodule/mnt").is_dir() {
        Path::new("/data/adb/metamodule/mnt")
    } else if Path::new("/data/adb/modules/meta-overlayfs/mnt").is_dir() {
        Path::new("/data/adb/modules/meta-overlayfs/mnt")
    } else {
        return;
    };

    let mod_name = match module_dir.file_name() {
        Some(n) => n,
        None => return,
    };

    let dst_mod = meta_mnt.join(mod_name);
    if let Err(e) = fs::create_dir_all(&dst_mod) {
        warnings.push(format!("meta-overlayfs sync mkdir failed: {e}"));
        return;
    }

    let stale_sys_prd = dst_mod.join("system/product");
    if stale_sys_prd.exists() {
        let _ = fs::remove_dir_all(&stale_sys_prd);
    }

    for part in ["system", "product"] {
        let src_part = module_dir.join(part);
        let dst_part = dst_mod.join(part);
        if dst_part.exists() {
            if let Err(e) = fs::remove_dir_all(&dst_part) {
                warnings.push(format!("meta-overlayfs sync cleanup failed ({part}): {e}"));
                continue;
            }
        }
        if !src_part.is_dir() {
            continue;
        }
        let cp_ok = Command::new("cp")
            .arg("-af")
            .arg(&src_part)
            .arg(&dst_mod)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !cp_ok {
            warnings.push(format!("meta-overlayfs cp -af failed ({part})"));
        }
    }
    apply_selinux_contexts(&dst_mod, system_root, warnings);
}

#[cfg(not(unix))]
fn sync_meta_overlayfs(_module_dir: &Path, _system_root: &Path, _warnings: &mut Vec<String>) {}

fn resolve_emoji_bytes(fam_cfg: &FamilyConfig, loaded: &[LoadedFont]) -> Result<Option<Vec<u8>>> {
    if let Some(ref src) = fam_cfg.source {
        let trimmed = src.trim();
        if !trimmed.is_empty() {
            let (slot_loaded, _) = load_font_sources(&[PathBuf::from(trimmed)])?;
            if let Some(lf) = slot_loaded
                .iter()
                .find(|l| l.is_preferred && l.metadata.recommended_slot == FontSlot::Emoji)
                .or_else(|| slot_loaded.iter().find(|l| l.is_preferred))
            {
                return Ok(Some(lf.bytes.clone()));
            }
        }
    }
    if let Some(ref p) = fam_cfg.variable_upright {
        return Ok(Some(fs::read(p)?));
    }
    if let Some((_, p)) = fam_cfg.static_files.iter().next() {
        return Ok(Some(fs::read(p)?));
    }
    if let Some(lf) = loaded.iter().find(|l| l.metadata.recommended_slot == FontSlot::Emoji) {
        return Ok(Some(lf.bytes.clone()));
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn deploy_explicit_family(
    slot: FontSlot,
    fam_cfg: &FamilyConfig,
    loaded: &[LoadedFont],
    target_dir: &Path,
    android_prefix: &str,
    cfg: &Config,
    line_height: f32,
    axis_overrides: &BTreeMap<String, f32>,
    otl_tags: &[String],
    deployed_fonts: &mut Vec<String>,
    preload_paths: &mut BTreeSet<String>,
    spoof_inputs: &mut Vec<Vec<u8>>,
    warnings: &mut Vec<String>,
) -> Result<Option<ResolvedFamily>> {
    if let Some(ref src) = fam_cfg.source {
        let trimmed = src.trim();
        if !trimmed.is_empty() {
            let (slot_loaded, slot_warnings) = load_font_sources(&[PathBuf::from(trimmed)])?;
            warnings.extend(slot_warnings);
            let norm = trimmed.replace('\\', "/").to_ascii_lowercase();
            let want_static = fam_cfg.prefer_static
                || norm.ends_with("/static")
                || norm.ends_with("/static/");
            let candidates: Vec<&LoadedFont> = if want_static {
                let statics = select_static_faces(&slot_loaded);
                if !statics.is_empty() {
                    statics
                } else {
                    slot_loaded.iter().filter(|l| l.is_preferred).collect()
                }
            } else {
                slot_loaded.iter().filter(|l| l.is_preferred).collect()
            };
            let slot_matches: Vec<&LoadedFont> = candidates
                .iter()
                .copied()
                .filter(|l| l.metadata.recommended_slot == slot)
                .collect();
            let preferred: Vec<&LoadedFont> = if !slot_matches.is_empty() {
                slot_matches
            } else {
                candidates
            };
            return deploy_loaded_matches(
                slot,
                &preferred,
                target_dir,
                android_prefix,
                cfg,
                line_height,
                axis_overrides,
                otl_tags,
                deployed_fonts,
                preload_paths,
                spoof_inputs,
                warnings,
            );
        }
    }

    if let Some(ref up_path) = fam_cfg.variable_upright {
        let up_bytes = read_font_ref(up_path, loaded)?;
        let meta = crate::font::inspect::inspect_font_bytes(&up_bytes, up_path, up_path, None)?;
        let available_axes: BTreeSet<String> = meta
            .first()
            .map(|m| m.axes.iter().map(|a| a.tag.clone()).collect())
            .unwrap_or_default();
        let has_ital_axis = available_axes.contains("ital");
        let processed = process_font_bytes(
            &up_bytes,
            line_height,
            axis_overrides,
            cfg.processing.normalize_vf_defaults,
            otl_tags,
            warnings,
            up_path,
        )?;
        let out_name = format!("Moji_{}_VF.ttf", slot.as_str());
        fs::write(target_dir.join(&out_name), &processed)?;
        deployed_fonts.push(out_name.clone());
        preload_paths.insert(format!("{android_prefix}/{out_name}"));
        if cfg.processing.ttc_spoof {
            spoof_inputs.push(processed);
        }

        let italic_file = if let Some(ref it_path) = fam_cfg.variable_italic {
            let it_bytes = read_font_ref(it_path, loaded)?;
            let it_proc = process_font_bytes(
                &it_bytes,
                line_height,
                axis_overrides,
                cfg.processing.normalize_vf_defaults,
                otl_tags,
                warnings,
                it_path,
            )?;
            let it_name = format!("Moji_{}_Italic_VF.ttf", slot.as_str());
            fs::write(target_dir.join(&it_name), &it_proc)?;
            deployed_fonts.push(it_name.clone());
            preload_paths.insert(format!("{android_prefix}/{it_name}"));
            if cfg.processing.ttc_spoof {
                spoof_inputs.push(it_proc);
            }
            Some(it_name)
        } else {
            None
        };

        return Ok(Some(ResolvedFamily::Variable {
            upright_file: out_name,
            italic_file,
            has_ital_axis,
            available_axes,
            fixed_axes: axis_overrides.clone(),
        }));
    }

    if !fam_cfg.static_files.is_empty() {
        let mut faces = BTreeMap::new();
        for (key, path_str) in &fam_cfg.static_files {
            let (w, is_it) = parse_static_key(key)?;
            let raw = read_font_ref(path_str, loaded)?;
            let proc_bytes = process_font_bytes(
                &raw,
                line_height,
                axis_overrides,
                false,
                otl_tags,
                warnings,
                path_str,
            )?;
            let style_tag = if is_it { "Italic" } else { "Normal" };
            let out_name = format!("Moji_{}_{}_{}.ttf", slot.as_str(), w, style_tag);
            fs::write(target_dir.join(&out_name), &proc_bytes)?;
            deployed_fonts.push(out_name.clone());
            preload_paths.insert(format!("{android_prefix}/{out_name}"));
            if cfg.processing.ttc_spoof {
                spoof_inputs.push(proc_bytes);
            }
            faces.insert((w, is_it), out_name);
        }
        if cfg.processing.bold_text {
            if let Some(m) = faces.get(&(500, false)).cloned() {
                faces.insert((400, false), m);
            }
            if let Some(mi) = faces.get(&(500, true)).cloned() {
                faces.insert((400, true), mi);
            }
        }
        return Ok(Some(ResolvedFamily::Static { faces }));
    }

    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn deploy_auto_detected_family(
    slot: FontSlot,
    loaded: &[LoadedFont],
    target_dir: &Path,
    android_prefix: &str,
    cfg: &Config,
    line_height: f32,
    axis_overrides: &BTreeMap<String, f32>,
    otl_tags: &[String],
    deployed_fonts: &mut Vec<String>,
    preload_paths: &mut BTreeSet<String>,
    spoof_inputs: &mut Vec<Vec<u8>>,
    warnings: &mut Vec<String>,
) -> Result<Option<ResolvedFamily>> {
    let matches: Vec<&LoadedFont> = loaded
        .iter()
        .filter(|l| l.is_preferred && l.metadata.recommended_slot == slot)
        .collect();
    deploy_loaded_matches(
        slot,
        &matches,
        target_dir,
        android_prefix,
        cfg,
        line_height,
        axis_overrides,
        otl_tags,
        deployed_fonts,
        preload_paths,
        spoof_inputs,
        warnings,
    )
}

#[allow(clippy::too_many_arguments)]
fn deploy_loaded_matches(
    slot: FontSlot,
    matches: &[&LoadedFont],
    target_dir: &Path,
    android_prefix: &str,
    cfg: &Config,
    line_height: f32,
    axis_overrides: &BTreeMap<String, f32>,
    otl_tags: &[String],
    deployed_fonts: &mut Vec<String>,
    preload_paths: &mut BTreeSet<String>,
    spoof_inputs: &mut Vec<Vec<u8>>,
    warnings: &mut Vec<String>,
) -> Result<Option<ResolvedFamily>> {
    if matches.is_empty() {
        return Ok(None);
    }

    let vf_up = matches
        .iter()
        .copied()
        .filter(|l| l.metadata.is_variable && !l.metadata.is_italic)
        .min_by_key(|l| vf_sort_key(l, slot));
    let vf_it = vf_up.and_then(|up| {
        let target_fam = up.metadata.family_name.to_ascii_lowercase();
        matches
            .iter()
            .copied()
            .filter(|l| {
                l.metadata.is_variable
                    && l.metadata.is_italic
                    && l.metadata.family_name.to_ascii_lowercase() == target_fam
            })
            .min_by_key(|l| vf_sort_key(l, slot))
    });

    if let Some(up) = vf_up {
        let available_axes: BTreeSet<String> =
            up.metadata.axes.iter().map(|a| a.tag.clone()).collect();
        let has_ital_axis = available_axes.contains("ital");
        let processed = process_font_bytes(
            &up.bytes,
            line_height,
            axis_overrides,
            cfg.processing.normalize_vf_defaults,
            otl_tags,
            warnings,
            &up.metadata.source_name,
        )?;
        let out_name = format!("Moji_{}_VF.ttf", slot.as_str());
        fs::write(target_dir.join(&out_name), &processed)?;
        deployed_fonts.push(out_name.clone());
        preload_paths.insert(format!("{android_prefix}/{out_name}"));
        if cfg.processing.ttc_spoof {
            spoof_inputs.push(processed);
        }

        let italic_file = if let Some(it) = vf_it {
            let it_proc = process_font_bytes(
                &it.bytes,
                line_height,
                axis_overrides,
                cfg.processing.normalize_vf_defaults,
                otl_tags,
                warnings,
                &it.metadata.source_name,
            )?;
            let it_name = format!("Moji_{}_Italic_VF.ttf", slot.as_str());
            fs::write(target_dir.join(&it_name), &it_proc)?;
            deployed_fonts.push(it_name.clone());
            preload_paths.insert(format!("{android_prefix}/{it_name}"));
            if cfg.processing.ttc_spoof {
                spoof_inputs.push(it_proc);
            }
            Some(it_name)
        } else {
            None
        };

        return Ok(Some(ResolvedFamily::Variable {
            upright_file: out_name,
            italic_file,
            has_ital_axis,
            available_axes,
            fixed_axes: axis_overrides.clone(),
        }));
    }

    let static_pool = pick_best_static_family(matches, slot);
    let mut faces = BTreeMap::new();
    for lf in static_pool {
        let w = snap_weight(lf.metadata.weight_class);
        let is_it = lf.metadata.is_italic;
        if faces.contains_key(&(w, is_it)) {
            continue;
        }
        let proc_bytes = process_font_bytes(
            &lf.bytes,
            line_height,
            axis_overrides,
            false,
            otl_tags,
            warnings,
            &lf.metadata.source_name,
        )?;
        let style_tag = if is_it { "Italic" } else { "Normal" };
        let out_name = format!("Moji_{}_{}_{}.ttf", slot.as_str(), w, style_tag);
        fs::write(target_dir.join(&out_name), &proc_bytes)?;
        deployed_fonts.push(out_name.clone());
        preload_paths.insert(format!("{android_prefix}/{out_name}"));
        if cfg.processing.ttc_spoof {
            spoof_inputs.push(proc_bytes);
        }
        faces.insert((w, is_it), out_name);
    }

    // Promote weight 500 to Regular 400 when bold_text is enabled.
    if cfg.processing.bold_text {
        if let Some(m) = faces.get(&(500, false)).cloned() {
            faces.insert((400, false), m);
        }
        if let Some(mi) = faces.get(&(500, true)).cloned() {
            faces.insert((400, true), mi);
        }
    }

    Ok(Some(ResolvedFamily::Static { faces }))
}

fn is_decorative_family(name_lower: &str) -> bool {
    const TAGS: &[&str] = &[
        "pixel", "dot", "grid", "line", "triangle", "circle", "square", "heart", "emoji",
    ];
    TAGS.iter().any(|t| name_lower.contains(t))
}

fn vf_sort_key(l: &LoadedFont, slot: FontSlot) -> (u8, u8, u8, usize, String) {
    let name_lower = l.metadata.family_name.to_ascii_lowercase();
    let has_wght = l.metadata.axes.iter().any(|a| a.tag == "wght");
    let decorative = is_decorative_family(&name_lower);
    let wrong_style = match slot {
        FontSlot::SansSerif | FontSlot::Serif => {
            name_lower.contains("mono") || name_lower.contains("condensed")
        }
        _ => false,
    };
    (
        u8::from(!has_wght),
        u8::from(decorative),
        u8::from(wrong_style),
        name_lower.len(),
        l.metadata.source_name.to_ascii_lowercase(),
    )
}

fn pick_best_static_family<'a>(matches: &[&'a LoadedFont], slot: FontSlot) -> Vec<&'a LoadedFont> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for lf in matches {
        if lf.metadata.is_variable {
            continue;
        }
        *counts
            .entry(lf.metadata.family_name.to_ascii_lowercase())
            .or_insert(0) += 1;
    }
    let Some(best_fam) = counts.into_iter().min_by_key(|(name, count)| {
        let decorative = is_decorative_family(name);
        let wrong_style = match slot {
            FontSlot::SansSerif | FontSlot::Serif => {
                name.contains("mono") || name.contains("condensed")
            }
            _ => false,
        };
        (
            u8::from(decorative),
            u8::from(wrong_style),
            std::cmp::Reverse(*count),
            name.len(),
            name.clone(),
        )
    }) else {
        return Vec::new();
    };
    matches
        .iter()
        .copied()
        .filter(|l| !l.metadata.is_variable && l.metadata.family_name.to_ascii_lowercase() == best_fam.0)
        .collect()
}

fn read_font_ref(path_or_entry: &str, loaded: &[LoadedFont]) -> Result<Vec<u8>> {
    let p = Path::new(path_or_entry);
    if p.is_file() {
        return fs::read(p).with_context(|| format!("Failed reading font {}", p.display()));
    }
    if let Some(lf) = loaded.iter().find(|l| {
        l.metadata.archive_entry.as_deref() == Some(path_or_entry)
            || l.metadata.source_name == path_or_entry
            || l.metadata.source_path == path_or_entry
    }) {
        return Ok(lf.bytes.clone());
    }
    bail!("Font source not found: {path_or_entry}")
}

fn process_font_bytes(
    raw: &[u8],
    line_height: f32,
    axis_overrides: &BTreeMap<String, f32>,
    normalize_vf_defaults: bool,
    otl_tags: &[String],
    warnings: &mut Vec<String>,
    label: &str,
) -> Result<Vec<u8>> {
    let mut sfnt = match SfntFont::parse(raw) {
        Ok(s) => s,
        Err(e) => {
            warnings.push(format!("{label}: binary patching skipped ({e})"));
            return Ok(raw.to_vec());
        }
    };

    let mut dirty = false;
    if (line_height - 1.0).abs() >= 0.001 {
        match scale_line_height(&mut sfnt, line_height) {
            Ok(c) => dirty |= c,
            Err(e) => warnings.push(format!("{label}: line height skipped ({e})")),
        }
    }
    if normalize_vf_defaults || !axis_overrides.is_empty() {
        match patch_vf_defaults(&mut sfnt, axis_overrides, normalize_vf_defaults) {
            Ok(c) => dirty |= c,
            Err(e) => warnings.push(format!("{label}: VF default patch skipped ({e})")),
        }
    }
    if !otl_tags.is_empty() {
        match freeze_otl_features(&mut sfnt, otl_tags) {
            Ok(c) => dirty |= c,
            Err(e) => warnings.push(format!("{label}: OTL freeze skipped ({e})")),
        }
    }

    if dirty {
        sfnt.build()
    } else {
        Ok(raw.to_vec())
    }
}

fn parse_static_key(key: &str) -> Result<(u16, bool)> {
    let lower = key.trim().to_ascii_lowercase();
    let (num_str, is_it) = if let Some(stripped) = lower.strip_suffix('i') {
        (stripped, true)
    } else {
        (lower.as_str(), false)
    };
    let w: u16 = num_str
        .parse()
        .with_context(|| format!("Invalid static weight key '{key}' (expected e.g. '400', '700i')"))?;
    Ok((snap_weight(w), is_it))
}

pub fn export_flashable_zip(
    output_zip: &Path,
    template_dir: &Path,
    staged_module_dir: &Path,
    cfg: &Config,
) -> Result<()> {
    if let Some(parent) = output_zip.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = File::create(output_zip)
        .with_context(|| format!("Failed creating {}", output_zip.display()))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    if template_dir.is_dir() {
        add_dir_to_zip(
            &mut zip,
            template_dir,
            template_dir,
            opts,
            &[
                "system",
                "product",
                "META-INF",
                "disable",
                "remove",
                "update",
                "skip_mount",
                "module.log",
            ],
        )?;
    }

    for part in ["system", "product"] {
        let gen_part = staged_module_dir.join(part);
        if gen_part.is_dir() {
            add_dir_to_zip(&mut zip, staged_module_dir, &gen_part, opts, &[])?;
        }
    }

    let cfg_toml = toml::to_string_pretty(cfg)?.replace("\r\n", "\n");
    zip.start_file("default_config.toml", opts)?;
    zip.write_all(cfg_toml.as_bytes())?;

    zip.finish()?;
    Ok(())
}

fn add_dir_to_zip(
    zip: &mut ZipWriter<File>,
    root: &Path,
    dir: &Path,
    opts: SimpleFileOptions,
    skip_top: &[&str],
) -> Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .collect();
    entries.sort();

    for path in entries {
        let rel = path.strip_prefix(root)?;
        if let Some(first) = rel.components().next() {
            let s = first.as_os_str().to_string_lossy();
            if skip_top.iter().any(|k| *k == s) {
                continue;
            }
        }
        if path.is_dir() {
            add_dir_to_zip(zip, root, &path, opts, skip_top)?;
        } else {
            let ext = path.extension().and_then(|e| e.to_str());
            if matches!(ext, Some("zip" | "log" | "bak" | "tmp")) {
                continue;
            }
            let name = rel.to_string_lossy().replace('\\', "/");
            let data = fs::read(&path)?;
            zip.start_file(name, opts)?;
            zip.write_all(&data)?;
        }
    }
    Ok(())
}
