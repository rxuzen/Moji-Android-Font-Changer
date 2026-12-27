use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const CURRENT_SCHEMA_VERSION: u32 = 1;
pub const CANONICAL_STATE_DIR: &str = "/data/adb/font_engine";
pub const CANONICAL_CONFIG_PATH: &str = "/data/adb/font_engine/config.toml";
pub const CANONICAL_PRELOAD_LIST: &str = "/data/adb/font_engine/preload.list";
pub const CANONICAL_WATCHDOG_STATE: &str = "/data/adb/font_engine/watchdog.state";
pub const CANONICAL_WATCHDOG_TRIPPED: &str = "/data/adb/font_engine/watchdog.tripped";
pub const CANONICAL_LOADER_CONF: &str = "/data/adb/font_engine/loader.conf";
pub const CANONICAL_GMS_BACKUP: &str = "/data/adb/font_engine/backup/gms_state.txt";
pub const DEBUG_FALLBACK_DIR: &str = "/data/local/tmp/font_engine_debug";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PixelPreset {
    #[default]
    ReplaceAll,
    Hybrid,
    KeepGoogleSans,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontSlot {
    SansSerif,
    SansSerifCondensed,
    Serif,
    Monospace,
    SerifMonospace,
    Emoji,
    LockscreenClock,
    OneUiSecNum,
}

impl FontSlot {
    pub fn as_str(&self) -> &'static str {
        match self {
            FontSlot::SansSerif => "sans_serif",
            FontSlot::SansSerifCondensed => "sans_serif_condensed",
            FontSlot::Serif => "serif",
            FontSlot::Monospace => "monospace",
            FontSlot::SerifMonospace => "serif_monospace",
            FontSlot::Emoji => "emoji",
            FontSlot::LockscreenClock => "lockscreen_clock",
            FontSlot::OneUiSecNum => "oneui_sec_num",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FamilyConfig {
    pub enabled: bool,
    /// Optional path to a `.zip`, `.ttf`/`.otf`/`.ttc`, or folder assigned explicitly to this slot.
    pub source: Option<String>,
    /// Optional single variable font path (upright).
    pub variable_upright: Option<String>,
    /// Optional dedicated variable italic font path.
    pub variable_italic: Option<String>,
    /// Optional static weight/style map: keys like "400", "700", "400i", "700i".
    pub static_files: BTreeMap<String, String>,
    /// Per-family OpenType variable axis overrides (e.g. "wdth" -> 100.0, "opsz" -> 14.0).
    pub axis_overrides: BTreeMap<String, f32>,
    /// Optional per-family line height multiplier (overrides global if set).
    pub line_height: Option<f32>,
    /// Optional per-family OTL feature tags (merged with global).
    pub otl_features: Vec<String>,
}

impl FamilyConfig {
    pub fn has_sources(&self) -> bool {
        self.source.as_deref().is_some_and(|s| !s.trim().is_empty())
            || self.variable_upright.is_some()
            || self.variable_italic.is_some()
            || !self.static_files.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FamiliesConfig {
    pub sans_serif: FamilyConfig,
    pub sans_serif_condensed: FamilyConfig,
    pub serif: FamilyConfig,
    pub monospace: FamilyConfig,
    pub serif_monospace: FamilyConfig,
    pub emoji: FamilyConfig,
    pub lockscreen_clock: FamilyConfig,
    pub oneui_sec_num: FamilyConfig,
}

impl Default for FamiliesConfig {
    fn default() -> Self {
        Self {
            sans_serif: FamilyConfig {
                enabled: true,
                ..Default::default()
            },
            sans_serif_condensed: FamilyConfig {
                enabled: true,
                ..Default::default()
            },
            serif: FamilyConfig {
                enabled: true,
                ..Default::default()
            },
            monospace: FamilyConfig {
                enabled: true,
                ..Default::default()
            },
            serif_monospace: FamilyConfig {
                enabled: true,
                ..Default::default()
            },
            emoji: FamilyConfig {
                enabled: true,
                ..Default::default()
            },
            lockscreen_clock: FamilyConfig {
                enabled: false,
                ..Default::default()
            },
            oneui_sec_num: FamilyConfig {
                enabled: false,
                ..Default::default()
            },
        }
    }
}

impl FamiliesConfig {
    pub fn get(&self, slot: FontSlot) -> &FamilyConfig {
        match slot {
            FontSlot::SansSerif => &self.sans_serif,
            FontSlot::SansSerifCondensed => &self.sans_serif_condensed,
            FontSlot::Serif => &self.serif,
            FontSlot::Monospace => &self.monospace,
            FontSlot::SerifMonospace => &self.serif_monospace,
            FontSlot::Emoji => &self.emoji,
            FontSlot::LockscreenClock => &self.lockscreen_clock,
            FontSlot::OneUiSecNum => &self.oneui_sec_num,
        }
    }

    pub fn get_mut(&mut self, slot: FontSlot) -> &mut FamilyConfig {
        match slot {
            FontSlot::SansSerif => &mut self.sans_serif,
            FontSlot::SansSerifCondensed => &mut self.sans_serif_condensed,
            FontSlot::Serif => &mut self.serif,
            FontSlot::Monospace => &mut self.monospace,
            FontSlot::SerifMonospace => &mut self.serif_monospace,
            FontSlot::Emoji => &mut self.emoji,
            FontSlot::LockscreenClock => &mut self.lockscreen_clock,
            FontSlot::OneUiSecNum => &mut self.oneui_sec_num,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessingConfig {
    pub line_height: f32,
    pub otl_features: Vec<String>,
    pub vf_default_axes: BTreeMap<String, f32>,
    pub normalize_vf_defaults: bool,
    pub bold_text: bool,
    pub ttc_spoof: bool,
}

impl Default for ProcessingConfig {
    fn default() -> Self {
        Self {
            line_height: 1.0,
            otl_features: Vec::new(),
            vf_default_axes: BTreeMap::new(),
            normalize_vf_defaults: true,
            bold_text: false,
            ttc_spoof: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AospConfig {
    #[serde(alias = "pixel_m3e_preset")]
    pub pixel_preset: PixelPreset,
    pub replace_lockscreen_clock: bool,
    pub gms_font_guard: bool,
    pub patch_fonts_xml: bool,
    pub patch_font_fallback_xml: bool,
}

impl Default for AospConfig {
    fn default() -> Self {
        Self {
            pixel_preset: PixelPreset::ReplaceAll,
            replace_lockscreen_clock: false,
            gms_font_guard: true,
            patch_fonts_xml: true,
            patch_font_fallback_xml: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OneUiConfig {
    pub smart_oneui_mode: bool,
    pub replace_sec_num: bool,
    pub patch_fonts_additional: bool,
    pub auto_tnum_sec_num: bool,
}

impl Default for OneUiConfig {
    fn default() -> Self {
        Self {
            smart_oneui_mode: true,
            replace_sec_num: false,
            patch_fonts_additional: true,
            auto_tnum_sec_num: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchdogConfig {
    pub enabled: bool,
    pub max_boot_failures: u32,
    pub max_systemui_crashes: u32,
    pub sysui_window_secs: u32,
    pub auto_reboot_on_sysui_loop: bool,
}

impl Default for WatchdogConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_boot_failures: 3,
            max_systemui_crashes: 4,
            sysui_window_secs: 90,
            auto_reboot_on_sysui_loop: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub schema_version: u32,
    pub profile_name: String,
    pub families: FamiliesConfig,
    pub processing: ProcessingConfig,
    pub aosp: AospConfig,
    pub oneui: OneUiConfig,
    pub watchdog: WatchdogConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            profile_name: "default".to_string(),
            families: FamiliesConfig::default(),
            processing: ProcessingConfig::default(),
            aosp: AospConfig::default(),
            oneui: OneUiConfig::default(),
            watchdog: WatchdogConfig::default(),
        }
    }
}

impl Config {
    /// Sanitizes numeric values into safe operating bounds.
    pub fn clamp(&mut self) {
        self.processing.line_height = self.processing.line_height.clamp(0.5, 2.0);
        for slot in [
            FontSlot::SansSerif,
            FontSlot::SansSerifCondensed,
            FontSlot::Serif,
            FontSlot::Monospace,
            FontSlot::SerifMonospace,
            FontSlot::Emoji,
            FontSlot::LockscreenClock,
            FontSlot::OneUiSecNum,
        ] {
            let fam = self.families.get_mut(slot);
            if let Some(lh) = fam.line_height {
                fam.line_height = Some(lh.clamp(0.5, 2.0));
            }
        }
        self.watchdog.max_boot_failures = self.watchdog.max_boot_failures.clamp(1, 10);
        self.watchdog.max_systemui_crashes = self.watchdog.max_systemui_crashes.clamp(1, 20);
        self.watchdog.sysui_window_secs = self.watchdog.sysui_window_secs.clamp(30, 300);
    }

    /// Loads a TOML config file non-destructively, migrating older schema versions while
    /// preserving all known user keys and writing a `.bak` copy before upgrading.
    pub fn load_or_migrate(path: &Path) -> Result<(Self, bool)> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("Failed to read config {}", path.display()))?;
        let mut cfg = Self::parse_and_migrate_str(&raw)?;
        let migrated = cfg.0.schema_version != cfg.1;
        if migrated {
            let bak = backup_path(path);
            let _ = fs::copy(path, &bak);
            cfg.0.schema_version = CURRENT_SCHEMA_VERSION;
            cfg.0.save(path)?;
        }
        Ok((cfg.0, migrated))
    }

    /// Parses TOML string, accepts legacy schema versions (including missing `schema_version`),
    /// preserves existing keys, and returns `(config, original_schema_version)`.
    pub fn parse_and_migrate_str(raw: &str) -> Result<(Self, u32)> {
        let value: toml::Value = toml::from_str(raw).context("Invalid TOML config syntax")?;
        let original_version = value
            .get("schema_version")
            .and_then(|v| v.as_integer())
            .map(|v| v.max(0) as u32)
            .unwrap_or(0);

        let mut cfg: Config = value
            .try_into()
            .context("Failed to deserialize config fields during migration")?;

        // Future migration hooks keyed on `original_version` go here non-destructively.
        if original_version < CURRENT_SCHEMA_VERSION {
            cfg.schema_version = CURRENT_SCHEMA_VERSION;
        }
        cfg.clamp();
        Ok((cfg, original_version))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create config dir {}", parent.display()))?;
        }
        let mut copy = self.clone();
        copy.clamp();
        let text = toml::to_string_pretty(&copy).context("Failed to serialize TOML config")?;
        // Always write LF line endings
        let text = text.replace("\r\n", "\n");
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text.as_bytes())
            .with_context(|| format!("Failed to write temp config {}", tmp.display()))?;
        fs::rename(&tmp, path)
            .with_context(|| format!("Failed to commit config {}", path.display()))?;
        Ok(())
    }

    /// Renders `watchdog.state` shell-sourceable key=value pairs (LF only, POSIX safe).
    pub fn render_watchdog_state(&self, existing_boot_fails: u32, existing_sysui_crashes: u32, last_good: u64) -> String {
        format!(
            "WATCHDOG_ENABLED={}\nBOOT_FAILS={}\nSYSUI_CRASHES={}\nMAX_BOOT_FAILS={}\nMAX_SYSUI_CRASHES={}\nSYSUI_WINDOW_SECS={}\nAUTO_REBOOT_ON_SYSUI_LOOP={}\nLAST_GOOD_BOOT={}\n",
            if self.watchdog.enabled { 1 } else { 0 },
            existing_boot_fails,
            existing_sysui_crashes,
            self.watchdog.max_boot_failures,
            self.watchdog.max_systemui_crashes,
            self.watchdog.sysui_window_secs,
            if self.watchdog.auto_reboot_on_sysui_loop { 1 } else { 0 },
            last_good,
        )
    }
}

fn backup_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WatchdogState {
    pub enabled: bool,
    pub boot_fails: u32,
    pub sysui_crashes: u32,
    pub max_boot_failures: u32,
    pub max_systemui_crashes: u32,
    pub sysui_window_secs: u32,
    pub auto_reboot_on_sysui_loop: bool,
    pub last_good_boot: u64,
    pub tripped: bool,
    pub tripped_reason: Option<String>,
    pub tripped_details: Option<String>,
}

impl WatchdogState {
    pub fn read_from(state_path: &Path, tripped_path: &Path) -> Self {
        let mut ws = WatchdogState {
            enabled: true,
            max_boot_failures: 3,
            max_systemui_crashes: 4,
            sysui_window_secs: 90,
            auto_reboot_on_sysui_loop: true,
            ..Default::default()
        };
        if let Ok(content) = fs::read_to_string(state_path) {
            for line in content.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    let v = v.trim();
                    match k.trim() {
                        "WATCHDOG_ENABLED" => ws.enabled = v == "1",
                        "BOOT_FAILS" => ws.boot_fails = v.parse().unwrap_or(0),
                        "SYSUI_CRASHES" => ws.sysui_crashes = v.parse().unwrap_or(0),
                        "MAX_BOOT_FAILS" => ws.max_boot_failures = v.parse().unwrap_or(3),
                        "MAX_SYSUI_CRASHES" => ws.max_systemui_crashes = v.parse().unwrap_or(4),
                        "SYSUI_WINDOW_SECS" => ws.sysui_window_secs = v.parse().unwrap_or(90),
                        "AUTO_REBOOT_ON_SYSUI_LOOP" => ws.auto_reboot_on_sysui_loop = v == "1",
                        "LAST_GOOD_BOOT" => ws.last_good_boot = v.parse().unwrap_or(0),
                        _ => {}
                    }
                }
            }
        }
        if tripped_path.is_file() {
            ws.tripped = true;
            if let Ok(details) = fs::read_to_string(tripped_path) {
                for line in details.lines() {
                    if let Some(reason) = line.strip_prefix("reason=") {
                        ws.tripped_reason = Some(reason.trim().to_string());
                        break;
                    }
                }
                ws.tripped_details = Some(details);
            }
        }
        ws
    }
}
