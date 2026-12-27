use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use font_engine::config::{
    Config, WatchdogState, CANONICAL_CONFIG_PATH, CANONICAL_GMS_BACKUP, CANONICAL_PRELOAD_LIST,
    CANONICAL_STATE_DIR, CANONICAL_WATCHDOG_STATE, CANONICAL_WATCHDOG_TRIPPED,
};
use font_engine::font::archive::{build_inspect_report, load_font_sources};
use font_engine::module_gen::{apply_to_module, export_flashable_zip};
use font_engine::rom::RomEnvironment;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "font-engine",
    version = "1.0.0",
    about = "Moji Font Engine - pure-Rust AOSP/Pixel & OneUI font engine"
)]
struct Cli {
    /// Emit structured JSON output for the Moji app and automation.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Inspect TTF, OTF, TTC, directories, or ZIP archives (Google Fonts aware).
    Inspect {
        /// Paths to fonts, folders, or `.zip` archives.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Apply config and fonts into a root module directory.
    Apply {
        #[arg(long, default_value = CANONICAL_CONFIG_PATH)]
        config: PathBuf,
        #[arg(long)]
        source: Vec<PathBuf>,
        #[arg(long, default_value = "/data/adb/modules/font_engine")]
        module_dir: PathBuf,
        #[arg(long, default_value = "/")]
        system_root: PathBuf,
        #[arg(long, default_value = CANONICAL_STATE_DIR)]
        state_dir: PathBuf,
    },
    /// Show current ROM, root stack, active config, and watchdog status.
    Status {
        #[arg(long, default_value = "/")]
        system_root: PathBuf,
        #[arg(long, default_value = CANONICAL_STATE_DIR)]
        state_dir: PathBuf,
    },
    /// Run diagnostic health checks across root manager, metamodule, Zygisk, XMLs, and watchdog.
    Doctor {
        #[arg(long, default_value = "/")]
        system_root: PathBuf,
        #[arg(long, default_value = CANONICAL_STATE_DIR)]
        state_dir: PathBuf,
    },
    /// Remove module overlay files (and optionally clear tripped watchdog state).
    Restore {
        #[arg(long, default_value = "/data/adb/modules/font_engine")]
        module_dir: PathBuf,
        #[arg(long, default_value = CANONICAL_STATE_DIR)]
        state_dir: PathBuf,
        #[arg(long)]
        clear_watchdog: bool,
    },
    /// Inspect, clear, or update boot/SystemUI crash-loop watchdog settings.
    Watchdog {
        #[command(subcommand)]
        action: WatchdogAction,
        #[arg(long, default_value = CANONICAL_STATE_DIR)]
        state_dir: PathBuf,
        #[arg(long, default_value = "/data/adb/modules/font_engine")]
        module_dir: PathBuf,
    },
    /// Manage the reversible Google Apps / GMS FontsProvider override.
    Gms {
        #[command(subcommand)]
        action: GmsAction,
        #[arg(long, default_value = CANONICAL_STATE_DIR)]
        state_dir: PathBuf,
    },
    /// Export a standalone flashable root module ZIP.
    ExportZip {
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value = CANONICAL_CONFIG_PATH)]
        config: PathBuf,
        #[arg(long)]
        source: Vec<PathBuf>,
        #[arg(long, default_value = "/data/adb/modules/font_engine")]
        template_dir: PathBuf,
        #[arg(long, default_value = "/")]
        system_root: PathBuf,
    },
}

#[derive(Subcommand)]
enum WatchdogAction {
    Status,
    Clear,
    Set {
        #[arg(long)]
        enabled: Option<bool>,
        #[arg(long)]
        max_boot_failures: Option<u32>,
        #[arg(long)]
        max_systemui_crashes: Option<u32>,
        #[arg(long)]
        sysui_window_secs: Option<u32>,
        #[arg(long)]
        auto_reboot: Option<bool>,
    },
}

#[derive(Subcommand)]
enum GmsAction {
    Status,
    Enable {
        /// Also delete GMS cached Noto_COLR_Emoji_Compat* files.
        #[arg(long)]
        include_emoji: bool,
    },
    Disable,
}

#[derive(Serialize)]
struct GmsGuardStatus {
    enabled: bool,
    provider_disabled: bool,
    updater_disabled: bool,
    cached_font_files: usize,
    backup_exists: bool,
}

#[derive(Serialize)]
struct StatusReport {
    environment: RomEnvironment,
    watchdog: WatchdogState,
    config_exists: bool,
    preload_count: usize,
    gms_backup_exists: bool,
}

#[derive(Serialize)]
struct DoctorCheck {
    name: String,
    status: &'static str,
    detail: String,
}

#[derive(Serialize)]
struct DoctorReport {
    environment: RomEnvironment,
    watchdog: WatchdogState,
    checks: Vec<DoctorCheck>,
    healthy: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Inspect { paths } => {
            let (loaded, warnings) = load_font_sources(&paths)?;
            let report = build_inspect_report(&loaded, warnings);
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("Inspected {} font face(s)", report.fonts.len());
                for f in &report.fonts {
                    let kind = if f.is_variable {
                        format!(
                            "VF [{}]",
                            f.axes
                                .iter()
                                .map(|a| format!("{}:{}..{}", a.tag, a.min, a.max))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    } else {
                        format!(
                            "Static w={} {}",
                            f.weight_class,
                            if f.is_italic { "italic" } else { "upright" }
                        )
                    };
                    println!(
                        "  - {} ({}) -> {:?} | {}",
                        f.family_name, f.subfamily_name, f.recommended_slot, kind
                    );
                }
                for w in &report.warnings {
                    eprintln!("WARN: {w}");
                }
            }
        }
        Commands::Apply {
            config,
            source,
            module_dir,
            system_root,
            state_dir,
        } => {
            let cfg = if config.is_file() {
                Config::load_or_migrate(&config)?.0
            } else {
                Config::default()
            };
            let probe = system_root == Path::new("/");
            let summary = apply_to_module(&cfg, &source, &module_dir, &system_root, &state_dir, probe)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                println!(
                    "Applied profile '{}' ({:?}): {} font(s), {} XML(s), {} preload path(s)",
                    summary.profile_name,
                    summary.rom_family,
                    summary.deployed_fonts.len(),
                    summary.patched_xmls.len(),
                    summary.preload_paths.len()
                );
                for w in &summary.warnings {
                    eprintln!("WARN: {w}");
                }
            }
        }
        Commands::Status {
            system_root,
            state_dir,
        } => {
            let probe = system_root == Path::new("/");
            let env = RomEnvironment::detect(&system_root, probe);
            let (ws_path, tr_path, pl_path, cfg_path, gms_path) = state_paths(&state_dir);
            let watchdog = WatchdogState::read_from(&ws_path, &tr_path);
            let preload_count = fs::read_to_string(&pl_path)
                .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
                .unwrap_or(0);
            let report = StatusReport {
                environment: env,
                watchdog,
                config_exists: cfg_path.is_file(),
                preload_count,
                gms_backup_exists: gms_path.is_file(),
            };
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "ROM: {:?} (Android {}, API {}, OneUI: {:?})",
                    report.environment.rom_family,
                    report.environment.android_version,
                    report.environment.api_level,
                    report.environment.oneui_version
                );
                println!(
                    "Root: {:?} | Metamodule: {} ({:?}) | Zygisk: {} | FontLoader: {}",
                    report.environment.root_manager,
                    report.environment.metamodule_present,
                    report.environment.metamodule_name,
                    report.environment.zygisk_detected,
                    report.environment.font_loader_installed
                );
                println!(
                    "Watchdog: enabled={} tripped={} ({:?}) | Preloads: {}",
                    report.watchdog.enabled,
                    report.watchdog.tripped,
                    report.watchdog.tripped_reason,
                    report.preload_count
                );
            }
        }
        Commands::Doctor {
            system_root,
            state_dir,
        } => {
            let probe = system_root == Path::new("/");
            let env = RomEnvironment::detect(&system_root, probe);
            let (ws_path, tr_path, _, _, _) = state_paths(&state_dir);
            let watchdog = WatchdogState::read_from(&ws_path, &tr_path);
            let mut checks = Vec::new();
            let mut healthy = true;

            if watchdog.tripped {
                healthy = false;
                checks.push(DoctorCheck {
                    name: "watchdog".into(),
                    status: "fail",
                    detail: format!(
                        "Watchdog auto-disabled module: {}",
                        watchdog.tripped_reason.as_deref().unwrap_or("unknown")
                    ),
                });
            } else {
                checks.push(DoctorCheck {
                    name: "watchdog".into(),
                    status: "ok",
                    detail: format!(
                        "Active (boot_fails={}/{}, sysui_max={})",
                        watchdog.boot_fails,
                        watchdog.max_boot_failures,
                        watchdog.max_systemui_crashes
                    ),
                });
            }

            if env.font_fallback_xml.is_some() || env.fonts_xml.is_some() {
                checks.push(DoctorCheck {
                    name: "system_xml".into(),
                    status: "ok",
                    detail: format!(
                        "fallback={} legacy={} additional={} customization={}",
                        env.font_fallback_xml.is_some(),
                        env.fonts_xml.is_some(),
                        env.fonts_additional_xml.is_some(),
                        env.fonts_customization_xml.is_some()
                    ),
                });
            } else {
                healthy = false;
                checks.push(DoctorCheck {
                    name: "system_xml".into(),
                    status: "fail",
                    detail: "No font_fallback.xml or fonts.xml found".into(),
                });
            }

            if matches!(
                env.root_manager,
                font_engine::rom::RootManager::KernelSu | font_engine::rom::RootManager::APatch
            ) && !env.metamodule_present
            {
                healthy = false;
                checks.push(DoctorCheck {
                    name: "metamodule".into(),
                    status: "warn",
                    detail: "KernelSU/APatch requires a mount metamodule (e.g. meta-overlayfs) to mount system/".into(),
                });
            } else {
                checks.push(DoctorCheck {
                    name: "metamodule".into(),
                    status: "ok",
                    detail: env
                        .metamodule_name
                        .clone()
                        .unwrap_or_else(|| "Built-in / offline".into()),
                });
            }

            checks.push(DoctorCheck {
                name: "zygisk_loader".into(),
                status: if env.font_loader_installed && env.zygisk_detected {
                    "ok"
                } else {
                    "info"
                },
                detail: format!(
                    "zygisk={}, font_loader={}",
                    env.zygisk_detected, env.font_loader_installed
                ),
            });

            let report = DoctorReport {
                environment: env,
                watchdog,
                checks,
                healthy,
            };
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("Moji Doctor (healthy={})", report.healthy);
                for c in &report.checks {
                    println!("  [{}] {}: {}", c.status.to_uppercase(), c.name, c.detail);
                }
            }
        }
        Commands::Restore {
            module_dir,
            state_dir,
            clear_watchdog,
        } => {
            let mod_name = module_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("font_engine");
            for part in ["system", "product"] {
                let dir = module_dir.join(part);
                if dir.is_dir() {
                    fs::remove_dir_all(&dir)
                        .with_context(|| format!("Failed removing {}", dir.display()))?;
                }
                for meta_base in [
                    "/data/adb/metamodule/mnt",
                    "/data/adb/modules/meta-overlayfs/mnt",
                ] {
                    let meta_dir = Path::new(meta_base).join(mod_name).join(part);
                    if meta_dir.is_dir() {
                        let _ = fs::remove_dir_all(&meta_dir);
                    }
                }
            }
            let (ws_path, tr_path, pl_path, cfg_path, gms_backup) = state_paths(&state_dir);
            let _ = fs::remove_file(&pl_path);
            let _ = fs::remove_file(state_dir.join("custom_emoji.enabled"));
            let _ = fs::remove_file(state_dir.join(".autoreboot_once"));

            // Restore GMS FontsProvider if previously disabled by Moji so Google apps return to stock too.
            if gms_backup.is_file() {
                if let Ok(txt) = fs::read_to_string(&gms_backup) {
                    for line in txt.lines() {
                        if let Some((comp, orig)) = line.split_once('=') {
                            if orig.trim() == "enabled" {
                                let _ = std::process::Command::new("pm")
                                    .args(["enable", comp.trim()])
                                    .output();
                            }
                        }
                    }
                }
                let _ = fs::write(state_dir.join("gms_guard.enabled"), b"0\n");
            }

            if clear_watchdog {
                let _ = fs::remove_file(&tr_path);
                let _ = fs::remove_file(module_dir.join("disable"));
                if state_dir.is_dir() {
                    let cfg = if cfg_path.is_file() {
                        Config::load_or_migrate(&cfg_path)
                            .map(|(c, _)| c)
                            .unwrap_or_default()
                    } else {
                        Config::default()
                    };
                    let prev = WatchdogState::read_from(&ws_path, &tr_path);
                    let _ = fs::write(
                        &ws_path,
                        cfg.render_watchdog_state(0, 0, prev.last_good_boot).as_bytes(),
                    );
                }
            }
            if cli.json {
                println!("{}", serde_json::json!({ "restored": true, "watchdog_cleared": clear_watchdog }));
            } else {
                println!("Restored module overlay to stock.");
            }
        }
        Commands::Watchdog {
            action,
            state_dir,
            module_dir,
        } => {
            let (ws_path, tr_path, _, cfg_path, _) = state_paths(&state_dir);
            match action {
                WatchdogAction::Status => {
                    let ws = WatchdogState::read_from(&ws_path, &tr_path);
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&ws)?);
                    } else {
                        println!(
                            "Watchdog enabled={} tripped={} boot_fails={}/{} sysui_max={} window={}s auto_reboot={}",
                            ws.enabled,
                            ws.tripped,
                            ws.boot_fails,
                            ws.max_boot_failures,
                            ws.max_systemui_crashes,
                            ws.sysui_window_secs,
                            ws.auto_reboot_on_sysui_loop
                        );
                    }
                }
                WatchdogAction::Clear => {
                    let _ = fs::remove_file(&tr_path);
                    let _ = fs::remove_file(module_dir.join("disable"));
                    let _ = fs::remove_file(state_dir.join(".autoreboot_once"));
                    let mut cfg = if cfg_path.is_file() {
                        Config::load_or_migrate(&cfg_path)?.0
                    } else {
                        Config::default()
                    };
                    let prev = WatchdogState::read_from(&ws_path, &tr_path);
                    cfg.watchdog.enabled = prev.enabled;
                    fs::create_dir_all(&state_dir)?;
                    fs::write(&ws_path, cfg.render_watchdog_state(0, 0, prev.last_good_boot).as_bytes())?;
                    if cli.json {
                        println!("{}", serde_json::json!({ "cleared": true, "module_enabled": true }));
                    } else {
                        println!("Watchdog counters, tripped marker, and module disable flag cleared.");
                    }
                }
                WatchdogAction::Set {
                    enabled,
                    max_boot_failures,
                    max_systemui_crashes,
                    sysui_window_secs,
                    auto_reboot,
                } => {
                    let mut cfg = if cfg_path.is_file() {
                        Config::load_or_migrate(&cfg_path)?.0
                    } else {
                        Config::default()
                    };
                    if let Some(v) = enabled {
                        cfg.watchdog.enabled = v;
                    }
                    if let Some(v) = max_boot_failures {
                        cfg.watchdog.max_boot_failures = v;
                    }
                    if let Some(v) = max_systemui_crashes {
                        cfg.watchdog.max_systemui_crashes = v;
                    }
                    if let Some(v) = sysui_window_secs {
                        cfg.watchdog.sysui_window_secs = v;
                    }
                    if let Some(v) = auto_reboot {
                        cfg.watchdog.auto_reboot_on_sysui_loop = v;
                    }
                    cfg.clamp();
                    cfg.save(&cfg_path)?;
                    let prev = WatchdogState::read_from(&ws_path, &tr_path);
                    fs::create_dir_all(&state_dir)?;
                    fs::write(
                        &ws_path,
                        cfg.render_watchdog_state(prev.boot_fails, prev.sysui_crashes, prev.last_good_boot)
                            .as_bytes(),
                    )?;
                    let ws = WatchdogState::read_from(&ws_path, &tr_path);
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&ws)?);
                    } else {
                        println!("Updated watchdog thresholds.");
                    }
                }
            }
        }
        Commands::Gms { action, state_dir } => {
            let (_, _, _, cfg_path, gms_backup) = state_paths(&state_dir);
            let flag_path = state_dir.join("gms_guard.enabled");
            let emoji_flag_path = state_dir.join("custom_emoji.enabled");
            const GMS1: &str = "com.google.android.gms/com.google.android.gms.fonts.provider.FontsProvider";
            const GMS2: &str = "com.google.android.gms/com.google.android.gms.fonts.update.UpdateSchedulerService";
            const GMS1_CLS: &str = "com.google.android.gms.fonts.provider.FontsProvider";
            const GMS2_CLS: &str = "com.google.android.gms.fonts.update.UpdateSchedulerService";

            match action {
                GmsAction::Status => {
                    let st = query_gms_status(&flag_path, &gms_backup, GMS1_CLS, GMS2_CLS);
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&st)?);
                    } else {
                        println!(
                            "GMS Font Guard: enabled={} provider_disabled={} updater_disabled={} cached_files={} backup={}",
                            st.enabled, st.provider_disabled, st.updater_disabled, st.cached_font_files, st.backup_exists
                        );
                    }
                }
                GmsAction::Enable { include_emoji } => {
                    fs::create_dir_all(gms_backup.parent().unwrap_or(&state_dir))?;
                    let cur = query_gms_status(&flag_path, &gms_backup, GMS1_CLS, GMS2_CLS);
                    if !gms_backup.is_file() {
                        let backup_txt = format!(
                            "{}={}\n{}={}\n",
                            GMS1,
                            if cur.provider_disabled { "disabled" } else { "enabled" },
                            GMS2,
                            if cur.updater_disabled { "disabled" } else { "enabled" },
                        );
                        fs::write(&gms_backup, backup_txt.as_bytes())?;
                    }
                    let _ = std::process::Command::new("pm").args(["disable", GMS1]).output();
                    let _ = std::process::Command::new("pm").args(["disable", GMS2]).output();

                    let clear_emoji = include_emoji
                        || fs::read_to_string(&emoji_flag_path)
                            .map(|s| s.trim() == "1")
                            .unwrap_or(false);
                    clear_gms_cached_fonts(clear_emoji);

                    fs::write(&flag_path, b"1\n")?;
                    if cfg_path.is_file() {
                        if let Ok((mut cfg, _)) = Config::load_or_migrate(&cfg_path) {
                            cfg.aosp.gms_font_guard = true;
                            let _ = cfg.save(&cfg_path);
                        }
                    }

                    let st = query_gms_status(&flag_path, &gms_backup, GMS1_CLS, GMS2_CLS);
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&st)?);
                    } else {
                        println!("Enabled Google Apps font override (GMS Font Guard). Force-stop Google apps to reload.");
                    }
                }
                GmsAction::Disable => {
                    fs::create_dir_all(&state_dir)?;
                    if gms_backup.is_file() {
                        if let Ok(txt) = fs::read_to_string(&gms_backup) {
                            for line in txt.lines() {
                                if let Some((comp, orig)) = line.split_once('=') {
                                    if orig.trim() == "enabled" {
                                        let _ = std::process::Command::new("pm")
                                            .args(["enable", comp.trim()])
                                            .output();
                                    }
                                }
                            }
                        }
                    } else {
                        let _ = std::process::Command::new("pm").args(["enable", GMS1]).output();
                        let _ = std::process::Command::new("pm").args(["enable", GMS2]).output();
                    }
                    fs::write(&flag_path, b"0\n")?;
                    if cfg_path.is_file() {
                        if let Ok((mut cfg, _)) = Config::load_or_migrate(&cfg_path) {
                            cfg.aosp.gms_font_guard = false;
                            let _ = cfg.save(&cfg_path);
                        }
                    }
                    let st = query_gms_status(&flag_path, &gms_backup, GMS1_CLS, GMS2_CLS);
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&st)?);
                    } else {
                        println!("Disabled GMS Font Guard and restored original GMS component state.");
                    }
                }
            }
        }
        Commands::ExportZip {
            output,
            config,
            source,
            template_dir,
            system_root,
        } => {
            let cfg = if config.is_file() {
                Config::load_or_migrate(&config)?.0
            } else {
                Config::default()
            };
            let stage_dir = std::env::temp_dir().join(format!("moji_export_{}", std::process::id()));
            if stage_dir.exists() {
                let _ = fs::remove_dir_all(&stage_dir);
            }
            fs::create_dir_all(&stage_dir)?;
            let state_stage = stage_dir.join("_state");
            let summary = apply_to_module(&cfg, &source, &stage_dir, &system_root, &state_stage, false)?;
            export_flashable_zip(&output, &template_dir, &stage_dir, &cfg)?;
            let _ = fs::remove_dir_all(&stage_dir);
            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "output": output.to_string_lossy(),
                        "summary": summary
                    })
                );
            } else {
                println!("Exported flashable ZIP to {}", output.display());
            }
        }
    }

    Ok(())
}

fn query_gms_status(flag_path: &Path, backup_path: &Path, cls1: &str, cls2: &str) -> GmsGuardStatus {
    let enabled = fs::read_to_string(flag_path)
        .map(|s| s.trim() == "1")
        .unwrap_or(false);
    let dump = std::process::Command::new("dumpsys")
        .args(["package", "com.google.android.gms"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();

    let mut in_disabled_block = false;
    let mut provider_disabled = false;
    let mut updater_disabled = false;
    for line in dump.lines() {
        let trimmed = line.trim();
        if trimmed == "disabledComponents:" {
            in_disabled_block = true;
            continue;
        }
        if in_disabled_block {
            if trimmed.is_empty() || trimmed.ends_with(':') {
                in_disabled_block = false;
                continue;
            }
            if trimmed == cls1 {
                provider_disabled = true;
            }
            if trimmed == cls2 {
                updater_disabled = true;
            }
        }
    }

    let cached_font_files = list_gms_cached_fonts(true).len();
    GmsGuardStatus {
        enabled,
        provider_disabled,
        updater_disabled,
        cached_font_files,
        backup_exists: backup_path.is_file(),
    }
}

fn list_gms_cached_fonts(include_emoji: bool) -> Vec<PathBuf> {
    let mut matches = Vec::new();
    let user_root = Path::new("/data/user");
    let users = match fs::read_dir(user_root) {
        Ok(u) => u,
        Err(_) => return matches,
    };
    for u in users.flatten() {
        let ot_dir = u.path().join("com.google.android.gms/files/fonts/opentype");
        let entries = match fs::read_dir(&ot_dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_google_font = name.starts_with("Google_Sans") || name.starts_with("Product_Sans");
            let is_emoji_compat = name.starts_with("Noto_COLR_Emoji_Compat");
            if is_google_font || (include_emoji && is_emoji_compat) {
                matches.push(entry.path());
            }
        }
    }
    matches
}

fn clear_gms_cached_fonts(include_emoji: bool) {
    for path in list_gms_cached_fonts(include_emoji) {
        let _ = fs::remove_file(path);
    }
}

fn state_paths(state_dir: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf, PathBuf) {
    if state_dir == Path::new(CANONICAL_STATE_DIR) {
        (
            PathBuf::from(CANONICAL_WATCHDOG_STATE),
            PathBuf::from(CANONICAL_WATCHDOG_TRIPPED),
            PathBuf::from(CANONICAL_PRELOAD_LIST),
            PathBuf::from(CANONICAL_CONFIG_PATH),
            PathBuf::from(CANONICAL_GMS_BACKUP),
        )
    } else {
        (
            state_dir.join("watchdog.state"),
            state_dir.join("watchdog.tripped"),
            state_dir.join("preload.list"),
            state_dir.join("config.toml"),
            state_dir.join("backup/gms_state.txt"),
        )
    }
}
