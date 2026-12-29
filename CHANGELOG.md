# Changelog

## v1.0.1

- Fixed bootloop when applying fonts from a restrictive `umask` (e.g. `077` in KernelSU WebUI) by normalizing overlay permissions to `0755`/`0644` (`root:root`) in `font-engine`, `post-fs-data.sh`, and `customize.sh`.
- Fixed multi-family ZIP detection so each slot picks its matching family, pairs upright/italic fonts by family name, prefers `wght` variable fonts over decorative/non-`wght` variants, and scopes VF-vs-static preference per slot.
- Simplified WebUI: removed line height and OpenType ligatures controls and replaced Weight Boost with `Normal`, `Medium`, and `Bold`.
- Removed legacy CFI/OhMyFont short-name overrides in favor of metadata-based detection.

## v1.0.0

- Initial release of **Moji Android Font Changer** by rxuzen.
- Unified pure-Rust font engine supporting Pixel, AOSP, and Samsung One UI.
- Bundled pure-C11 Zygisk font preloader for Android 12-17.
- Automatic `/sdcard/Moji` workspace with `Sans`, `Serif`, `Mono`, and `Backup` folders.
- Built-in WebUI with per-slot Font Explorer (`Sans`, `Serif`, `Mono`) inside Magisk, KernelSU, and APatch.
- Two-stage boot and SystemUI crash-loop watchdog plus reversible GMS Font Guard.
