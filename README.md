<div align="center">

<img src="logo.svg" width="96" height="96" alt="Moji Logo" />

# Moji

Root module for replacing Android system fonts with Rust, a Zygisk preloader, and a built-in WebUI.

[![Android 12-17](https://img.shields.io/badge/Android-12--17-3DDC84?style=for-the-badge&logo=android&logoColor=white&labelColor=1E2436)](https://github.com/rxuzen/Moji-Android-Font-Changer/releases)
[![Release](https://img.shields.io/github/v/release/rxuzen/Moji-Android-Font-Changer?style=for-the-badge&logo=github&logoColor=white&label=Release&color=334580&labelColor=1E2436)](https://github.com/rxuzen/Moji-Android-Font-Changer/releases)
[![Downloads](https://img.shields.io/github/downloads/rxuzen/Moji-Android-Font-Changer/total?style=for-the-badge&label=Downloads&color=334580&labelColor=1E2436)](https://github.com/rxuzen/Moji-Android-Font-Changer/releases)
[![License](https://img.shields.io/badge/License-GPL--3.0-334580?style=for-the-badge&logo=gnu&logoColor=white&labelColor=1E2436)](LICENSE)

</div>

---

## Features

- **Smart Font Detection:** Reads internal metadata so multi-family ZIPs and variable or static fonts work out of the box.
- **Built-in WebUI:** Browse with the Font Picker, switch **Weight** (`Regular` / `Medium`), and manage config backups.
- **One-Tap Action:** Press the module's **Action** button to auto-apply fonts directly from `/sdcard/Moji`.
- **Zygisk Preloader:** Loads custom fonts early so apps do not break when system folders are hidden.
- **Watchdog & GMS Guard:** Auto-disables on boot loops and stops Google Play Services from resetting your fonts.

---

## Folder Layout (`/sdcard/Moji`)

| Folder | Where it shows | Notes |
| --- | --- | --- |
| `Sans` | System UI, menus, and most apps | Put static fonts in `Sans/Static` |
| `Serif` | Reading apps and websites using Serif | Put static fonts in `Serif/Static` |
| `Mono` | Terminals, code, and fixed-width text | Put static fonts in `Mono/Static` |
| `Backup` | Saved configs (`.toml`) | Managed in the WebUI |

> Supports `.zip`, `.ttf`, `.otf`, and `.ttc`. Optional toggles also replace the lockscreen clock (Pixel/AOSP) and One UI numbers (`sec-num`).

---

## Requirements

- **Android 12-17** (API 29+ minimum) with **Pixel / AOSP** or **One UI**
- **Magisk**, **KernelSU**, or **APatch**
- Mount metamodule (`meta-overlayfs` or `Hybrid Mount`) on KernelSU / APatch
- **Zygisk** (`ZygiskNext`, `ReZygisk`, or Magisk Zygisk) - needed when module unmount is enabled

---

## Install

1. Download `Moji-v1.1.1.zip` from [Releases](https://github.com/rxuzen/Moji-Android-Font-Changer/releases).
2. Flash it in your root manager (**Modules -> Install from storage**) and reboot.
3. Put your fonts in `/sdcard/Moji` (or pick any font in the WebUI).
4. Open the WebUI, tap **Apply**, then **Reboot**.

To go back to stock fonts, tap **Reset to Stock** twice in the WebUI and reboot.

---

## Safe Recovery

If you ever need to disable Moji manually:

- **KernelSU:** Press **Volume Down 3+ times** after the first boot screen ([rescue guide](https://kernelsu.org/guide/rescue-from-bootloop.html)).
- **APatch:** Follow the [APatch rescue guide](https://apatch.dev/rescue-bootloop).
- **Magisk:** Boot into Safe Mode, or run `adb wait-for-device shell magisk --remove-modules`.

---

<div align="center">

Made by **rxuzen** | Licensed under [GPL-3.0](LICENSE)

</div>
