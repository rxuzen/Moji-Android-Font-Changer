<div align="center">

<img src="logo.svg" width="96" height="96" alt="Moji Logo" />

# Moji

### Android Font Changer

Change your Android system fonts cleanly across Pixel, AOSP, and Samsung One UI.

[![Android 12-17](https://img.shields.io/badge/Android-12--17-3DDC84?style=for-the-badge&logo=android&logoColor=white&labelColor=1E2436)](https://github.com/rxuzen/Moji-Android-Font-Changer/releases)
[![Release](https://img.shields.io/github/v/release/rxuzen/Moji-Android-Font-Changer?style=for-the-badge&logo=github&logoColor=white&label=Release&color=334580&labelColor=1E2436)](https://github.com/rxuzen/Moji-Android-Font-Changer/releases)
[![Downloads](https://img.shields.io/github/downloads/rxuzen/Moji-Android-Font-Changer/total?style=for-the-badge&label=Downloads&color=334580&labelColor=1E2436)](https://github.com/rxuzen/Moji-Android-Font-Changer/releases)
[![License](https://img.shields.io/badge/License-GPL--3.0-334580?style=for-the-badge&logo=gnu&logoColor=white&labelColor=1E2436)](LICENSE)

</div>

---

## About

**Moji Android Font Changer** is a lightweight, all-in-one root module that lets you replace your phone's system fonts without breaking layouts, emoji, or system stability.

Everything is built into a single module, including a Material You dynamic-themed **WebUI** with a built-in **Font Explorer** right inside your root manager. Just drop your fonts into `/sdcard/Moji` (`Sans`, `Serif`, or `Mono`), choose what goes where in the WebUI, and apply.

---

## Features

- **Works Across Root Managers:** Supports **Magisk**, **KernelSU / KernelSU-Next**, and **APatch**, with automatic update checks.
- **Built for Modern Android (12-17):** Tailored for **Pixel / AOSP** and **Samsung One UI**.
- **Simple Role Folders (`/sdcard/Moji`):** Drop any `.zip`, `.ttf`, `.otf`, or `.ttc` font into `Sans`, `Serif`, or `Mono` and the engine detects it automatically.
- **Built-In WebUI & Font Explorer:** Pick which font goes into **Sans**, **Serif**, or **Mono**, adjust weight boost, line height, OpenType ligatures, and ROM options with Material You dynamic colors by default.
- **GMS Font Guard:** Stops Google apps from overriding your custom fonts back to stock.
- **Built-In Crash Protection:** Automatically disables itself and restores stock fonts if a boot or SystemUI crash loop ever happens.

---

## Folder Layout (`/sdcard/Moji`)

When installed, Moji creates four folders in your phone's internal storage:

- **`/sdcard/Moji/Sans`** - Main system font (`.zip`, `.ttf`, `.otf`, or `.ttc`).
- **`/sdcard/Moji/Serif`** - Serif font (`.zip`, `.ttf`, `.otf`, or `.ttc`).
- **`/sdcard/Moji/Mono`** - Monospace font (`.zip`, `.ttf`, `.otf`, or `.ttc`).
- **`/sdcard/Moji/Backup`** - Stores your saved configuration backups from the WebUI.

---

## Requirements

- Rooted Android device (**Android 12-17** recommended; basic support from Android 10+)
- **Magisk**, **KernelSU / KernelSU-Next**, or **APatch**
- On **KernelSU / APatch**, make sure a mount metamodule (such as `meta-overlayfs` or `Hybrid Mount`) is installed
- *(Optional)* **Zygisk** (`ZygiskNext`, `ReZygisk`, or Magisk Zygisk) for instant app-level font preloading

---

## How to Install

1. **Download** the latest `Moji-v1.0.0.zip` from [Releases](https://github.com/rxuzen/Moji-Android-Font-Changer/releases).
2. **Flash the module** in your root manager (**Modules -> Install from storage**) and **reboot**.
3. **Add your fonts** into `/sdcard/Moji/Sans`, `/sdcard/Moji/Serif`, or `/sdcard/Moji/Mono` (`.zip` packs and individual font files both work).
4. **Open the WebUI** by tapping **Open** on **Moji Android Font Changer** in your root manager:
   - Fonts placed in `Sans`, `Serif`, or `Mono` are detected automatically, or tap any slot to pick a specific file or folder with the **Font Explorer**.
   - Adjust any toggles you want (Weight Boost, Line Height, One UI / Pixel options, GMS Guard).
   - Tap **Apply Fonts**, then **Reboot**.

To go back to stock fonts anytime, open the WebUI and tap **Reset to Stock** twice, then reboot.

---

## Safe Recovery

Moji includes automatic crash-loop protection, so your phone should always recover on its own. If you ever need to disable modules manually:

- **KernelSU / KernelSU-Next:** Press **Volume Down 3+ times** after the first boot screen ([rescue guide](https://kernelsu.org/guide/rescue-from-bootloop.html)).
- **APatch:** Follow the [APatch rescue guide](https://apatch.dev/rescue-bootloop).
- **Magisk:** Boot into Safe Mode, or run `adb wait-for-device shell magisk --remove-modules`.

---

<div align="center">

Made by **rxuzen** | Licensed under [GPL-3.0](LICENSE)

</div>
