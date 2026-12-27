use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RomFamily {
    #[serde(alias = "aosp_pixel_m3e")]
    Pixel,
    OneUi,
    GenericAosp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RootManager {
    KernelSu,
    APatch,
    Magisk,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RomEnvironment {
    pub api_level: u32,
    pub android_version: String,
    pub oneui_version: Option<String>,
    pub device_model: String,
    pub rom_family: RomFamily,
    pub root_manager: RootManager,
    pub metamodule_present: bool,
    pub metamodule_name: Option<String>,
    pub zygisk_detected: bool,
    pub font_loader_installed: bool,
    pub font_fallback_xml: Option<String>,
    pub fonts_xml: Option<String>,
    pub fonts_additional_xml: Option<String>,
    pub fonts_customization_xml: Option<String>,
    pub has_oneui_sans_vf: bool,
    pub has_sec_num_vf: bool,
    pub has_google_sans_flex: bool,
}

impl RomEnvironment {
    /// Detects the environment against a given `system_root` (pass `/` on Android, or a mock
    /// directory during offline host tests).
    pub fn detect(system_root: &Path, probe_props: bool) -> Self {
        let font_fallback_rel = "system/etc/font_fallback.xml";
        let fonts_rel = "system/etc/fonts.xml";
        let fonts_additional_rel = "system/etc/fonts_additional.xml";
        let fonts_custom_candidates = [
            "product/etc/fonts_customization.xml",
            "system/product/etc/fonts_customization.xml",
        ];

        let font_fallback_xml = exists_path(system_root, font_fallback_rel);
        let fonts_xml = exists_path(system_root, fonts_rel);
        let fonts_additional_xml = exists_path(system_root, fonts_additional_rel);
        let fonts_customization_xml = fonts_custom_candidates
            .iter()
            .find_map(|rel| exists_path(system_root, rel));

        let fallback_content = font_fallback_xml
            .as_deref()
            .and_then(|p| fs::read_to_string(p).ok())
            .unwrap_or_default();
        let fonts_content = fonts_xml
            .as_deref()
            .and_then(|p| fs::read_to_string(p).ok())
            .unwrap_or_default();
        let custom_content = fonts_customization_xml
            .as_deref()
            .and_then(|p| fs::read_to_string(p).ok())
            .unwrap_or_default();

        let has_oneui_sans_vf = fallback_content.contains("OneUISans-VF.ttf")
            || fonts_content.contains("OneUISans-VF.ttf")
            || exists_path(system_root, "system/fonts/OneUISans-VF.ttf").is_some();
        let has_sec_num_vf = fallback_content.contains("SECNum-VF.ttf")
            || fonts_content.contains("SECNum-VF.ttf")
            || exists_path(system_root, "system/fonts/SECNum-VF.ttf").is_some();
        let has_google_sans_flex = custom_content.contains("google-sans-flex")
            || custom_content.contains("GoogleSansFlex");

        let (api_level, android_version, oneui_version, device_model) = if probe_props {
            let api = getprop("ro.build.version.sdk")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            let rel = getprop("ro.build.version.release").unwrap_or_else(|| "unknown".into());
            let oneui = getprop("ro.build.version.oneui").filter(|s| !s.is_empty());
            let model = getprop("ro.product.model").unwrap_or_else(|| "unknown".into());
            (api, rel, oneui, model)
        } else {
            (0, "offline".into(), None, "offline".into())
        };

        let is_oneui = oneui_version.is_some()
            || fonts_additional_xml.is_some()
            || has_oneui_sans_vf
            || fallback_content.contains("name=\"sec\"")
            || fonts_content.contains("name=\"sec\"");

        let is_pixel = !is_oneui
            && (has_google_sans_flex
                || custom_content.contains("variable-display-large")
                || custom_content.contains("google-sans"));

        let rom_family = if is_oneui {
            RomFamily::OneUi
        } else if is_pixel {
            RomFamily::Pixel
        } else {
            RomFamily::GenericAosp
        };

        let (root_manager, metamodule_present, metamodule_name, zygisk_detected, font_loader_installed) =
            if probe_props {
                detect_root_stack()
            } else {
                (RootManager::Unknown, false, None, false, false)
            };

        Self {
            api_level,
            android_version,
            oneui_version,
            device_model,
            rom_family,
            root_manager,
            metamodule_present,
            metamodule_name,
            zygisk_detected,
            font_loader_installed,
            font_fallback_xml,
            fonts_xml,
            fonts_additional_xml,
            fonts_customization_xml,
            has_oneui_sans_vf,
            has_sec_num_vf,
            has_google_sans_flex,
        }
    }

    pub fn resolve_product_custom_rel_path(system_root: &Path) -> &'static str {
        if system_root.join("product/etc/fonts_customization.xml").is_file() {
            "product/etc/fonts_customization.xml"
        } else {
            "system/product/etc/fonts_customization.xml"
        }
    }
}

fn exists_path(root: &Path, rel: &str) -> Option<String> {
    let p: PathBuf = root.join(rel);
    if p.is_file() {
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    }
}

fn getprop(key: &str) -> Option<String> {
    let out = Command::new("getprop").arg(key).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn detect_root_stack() -> (RootManager, bool, Option<String>, bool, bool) {
    // IMPORTANT: KSU and APatch fake MAGISK_VER_CODE; check KSU and APATCH first!
    let ksu_env = std::env::var("KSU").ok().as_deref() == Some("true");
    let apatch_env = std::env::var("APATCH").ok().as_deref() == Some("true");

    let manager = if ksu_env || Path::new("/data/adb/ksud").exists() || Path::new("/data/adb/ksu").exists() {
        RootManager::KernelSu
    } else if apatch_env || Path::new("/data/adb/apd").exists() || Path::new("/data/adb/ap").exists() {
        RootManager::APatch
    } else if std::env::var("MAGISK_VER_CODE").is_ok()
        || Path::new("/data/adb/magisk").exists()
        || Command::new("magisk").arg("-V").output().map(|o| o.status.success()).unwrap_or(false)
    {
        RootManager::Magisk
    } else {
        RootManager::Unknown
    };

    let modules_dir = Path::new("/data/adb/modules");
    let mut metamodule_present = manager == RootManager::Magisk;
    let mut metamodule_name = if manager == RootManager::Magisk {
        Some("Magisk Magic Mount".to_string())
    } else {
        None
    };
    let mut zygisk_detected = false;
    let mut font_loader_installed = false;

    if let Ok(entries) = fs::read_dir(modules_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || path.join("disable").exists() || path.join("remove").exists() {
                continue;
            }
            let dir_name = entry.file_name().to_string_lossy().to_lowercase();
            let prop_text = fs::read_to_string(path.join("module.prop")).unwrap_or_default();
            let prop_lower = prop_text.to_lowercase();

            if dir_name == "font_loader"
                || dir_name == "font-loader"
                || (dir_name == "font_engine" && path.join("zygisk").is_dir())
            {
                font_loader_installed = true;
            }
            if (dir_name.contains("zygisk")
                || prop_lower.contains("zygisknext")
                || prop_lower.contains("rezygisk")
                || prop_lower.contains("neozygisk"))
                && dir_name != "font_loader"
                && dir_name != "font-loader"
            {
                zygisk_detected = true;
            }
            let is_meta = prop_text.lines().any(|l| {
                let t = l.trim();
                t == "metamodule=1" || t == "metamodule=true"
            }) || dir_name.contains("meta-overlayfs")
                || dir_name.contains("magic_mount")
                || dir_name.contains("hybrid_mount")
                || dir_name.contains("mountify");
            if is_meta {
                metamodule_present = true;
                metamodule_name = prop_text
                    .lines()
                    .find_map(|l| l.strip_prefix("name="))
                    .map(|s| s.trim().to_string())
                    .or_else(|| Some(entry.file_name().to_string_lossy().into_owned()));
            }
        }
    }

    if !zygisk_detected && manager == RootManager::Magisk {
        if let Ok(out) = Command::new("magisk").args(["--sqlite", "SELECT value FROM settings WHERE key='zygisk';"]).output() {
            let s = String::from_utf8_lossy(&out.stdout);
            if s.contains("value=1") {
                zygisk_detected = true;
            }
        }
    }

    (manager, metamodule_present, metamodule_name, zygisk_detected, font_loader_installed)
}
