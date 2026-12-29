<div align="center">

<img src="logo.svg" width="96" height="96" alt="Moji Logo" />

# Moji

### Android Font Changer

Replace system fonts cleanly across Pixel, AOSP, and Samsung One UI.

[![Android 12-17](https://img.shields.io/badge/Android-12--17-3DDC84?style=for-the-badge&logo=android&logoColor=white&labelColor=1E2436)](https://github.com/rxuzen/Moji-Android-Font-Changer/releases)
[![Release](https://img.shields.io/github/v/release/rxuzen/Moji-Android-Font-Changer?style=for-the-badge&logo=github&logoColor=white&label=Release&color=334580&labelColor=1E2436)](https://github.com/rxuzen/Moji-Android-Font-Changer/releases)
[![Downloads](https://img.shields.io/github/downloads/rxuzen/Moji-Android-Font-Changer/total?style=for-the-badge&label=Downloads&color=334580&labelColor=1E2436)](https://github.com/rxuzen/Moji-Android-Font-Changer/releases)
[![License](https://img.shields.io/badge/License-GPL--3.0-334580?style=for-the-badge&logo=gnu&logoColor=white&labelColor=1E2436)](LICENSE)

</div>

---

## About

**Moji Android Font Changer** is an all-in-one root module that replaces Android system fonts using a Rust font engine, a Zygisk preloader, and a built-in **WebUI** with a **Font Explorer**.

Drop `.zip`, `.ttf`, `.otf`, or `.ttc` fonts into `/sdcard/Moji`, pick them per slot in the WebUI, apply, and reboot.

---

## Features

- **Cross-Root Support:** Works on **Magisk**, **KernelSU / KernelSU-Next**, and **APatch** for **Pixel / AOSP** and **Samsung One UI** (Android 12-17, API 29+).
- **Smart Metadata Detection:** Multi-family ZIPs containing Sans, Serif, and Mono variants are sorted by internal font metadata so each slot gets its matching family and paired italics.
- **Variable & Static Fonts:** Prefers variable fonts with a `wght` axis per slot over static copies and non-`wght` display variants; deduplicates static families and prefers `.ttf` over `.otf`.
- **WebUI & Smart Font Picker:** Pick fonts for **Sans**, **Serif**, and **Mono** with live metadata, search, inline ZIP **Variable** / **Static** selection, **Weight** (`Regular`, `Medium`), One UI / Pixel options, **GMS Font Guard**, **Font Preloader**, **Skip DenyList**, **Boot Watchdog**, and backups.
- **Zygisk Font Preloader:** Zero-hook preloader that loads custom fonts early before unmount.
- **Crash-Loop Watchdog:** Fixes overlay permissions (`0755`/`0644`, `root:root`) regardless of caller `umask` and disables the module after repeated boot failures or SystemUI crash loops.
- **GMS Font Guard:** Reversibly stops Google Play Services from resetting your custom fonts to stock.

---

## Folder Layout (`/sdcard/Moji`)

- **`/sdcard/Moji/Sans`** - Sans font (`.zip`, `.ttf`, `.otf`, or `.ttc`); put static fonts in `Sans/Static`
- **`/sdcard/Moji/Serif`** - Serif font (`.zip`, `.ttf`, `.otf`, or `.ttc`); put static fonts in `Serif/Static`
- **`/sdcard/Moji/Mono`** - Monospace font (`.zip`, `.ttf`, `.otf`, or `.ttc`); put static fonts in `Mono/Static`
- **`/sdcard/Moji/Backup`** - Saved configuration backups (`.toml`)

> You can also pick **Static** directly inside a dual variable/static ZIP from the WebUI Font Picker, or tap the module's **Action** button to auto-apply from `/sdcard/Moji`.

---

## Requirements

- Rooted Android device (**Android 12-17** recommended, API 29+ minimum)
- **Magisk**, **KernelSU / KernelSU-Next**, or **APatch**
- On **KernelSU / APatch**, an active mount metamodule (`meta-overlayfs` or `Hybrid Mount`)
- *(Optional)* **Zygisk** (`ZygiskNext`, `ReZygisk`, or Magisk Zygisk) for early app font preloading

---

## How to Install

1. **Download** the latest `Moji-v1.1.0.zip` from [Releases](https://github.com/rxuzen/Moji-Android-Font-Changer/releases).
2. **Flash the module** in your root manager (**Modules -> Install from storage**) and **reboot**.
3. **Add your fonts** to `/sdcard/Moji/Sans`, `/sdcard/Moji/Serif`, or `/sdcard/Moji/Mono`.
4. **Open the WebUI** in your root manager:
   - Fonts in `Sans`, `Serif`, and `Mono` are detected automatically, or tap a slot to browse with the **Font Explorer** (multi-family ZIPs work for all three slots).
   - Pick **Weight** (`Regular` or `Medium`) and adjust One UI / Pixel or system options.
   - Tap **Apply Fonts**, then **Reboot**.

To revert to stock fonts, open the WebUI, tap **Reset to Stock** twice, and reboot.

---

## Safe Recovery

Moji automatically disables itself and restores stock state if the boot watchdog trips. If you ever need to disable modules manually:

- **KernelSU / KernelSU-Next:** Press **Volume Down 3+ times** after the first boot screen ([rescue guide](https://kernelsu.org/guide/rescue-from-bootloop.html)).
- **APatch:** Follow the [APatch rescue guide](https://apatch.dev/rescue-bootloop).
- **Magisk:** Boot into Safe Mode, or run `adb wait-for-device shell magisk --remove-modules`.

---

<div align="center">

Made by **rxuzen** | Licensed under [GPL-3.0](LICENSE)

</div>
