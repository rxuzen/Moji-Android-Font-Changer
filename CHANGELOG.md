# Changelog

## v1.1.1

- Removed **Skip DenyList** to fix random app crashes and system hangs when `/system/fonts` is unmounted.

## v1.1.0

- Redesigned Font Picker with search, quick folder chips, live font info, and Variable/Static selection for ZIPs.
- Added `/sdcard/Moji/{Sans,Serif,Mono}/Static` subfolders for static fonts.
- Action button now applies fonts directly from `/sdcard/Moji` without opening the WebUI.
- Added **Skip DenyList** (on by default) to keep DenyListed apps on stock fonts.
- Simplified Weight to **Regular** / **Medium**, added a Backups modal, and showed currently applied fonts in the WebUI.

## v1.0.1

- Fixed bootloop caused by restrictive overlay file permissions (`0700`/`0600`).
- Fixed multi-family ZIP detection so each slot gets its matching family and paired italics.
- Simplified the WebUI controls (Weight presets only).
- Dropped legacy CFI/OhMyFont short-name overrides in favor of metadata detection.

## v1.0.0

- Initial release of **Moji Android Font Changer** by rxuzen.
- Unified pure-Rust font engine supporting Pixel, AOSP, and Samsung One UI.
- Bundled pure-C11 Zygisk font preloader for Android 12-17.
- Automatic `/sdcard/Moji` workspace with `Sans`, `Serif`, `Mono`, and `Backup` folders.
- Built-in WebUI with per-slot Font Explorer (`Sans`, `Serif`, `Mono`) inside Magisk, KernelSU, and APatch.
- Two-stage boot and SystemUI crash-loop watchdog plus reversible GMS Font Guard.
