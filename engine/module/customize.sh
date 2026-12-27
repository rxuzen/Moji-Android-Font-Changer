#!/system/bin/sh
# Moji Engine installer - cross-root safe (KernelSU / APatch / Magisk)

if [ -z "$API" ]; then
  API=$(getprop ro.build.version.sdk 2>/dev/null)
fi
[ -z "$API" ] && API=0
[ "$API" -lt 29 ] && abort "! Requires Android 10 (API 29+)."

# Detect root manager (KSU and APatch fake MAGISK_VER_CODE, so test them first)
if [ "$KSU" = "true" ]; then
  ROOT_MGR="KernelSU"
elif [ "$APATCH" = "true" ]; then
  ROOT_MGR="APatch"
elif [ -n "$MAGISK_VER_CODE" ]; then
  ROOT_MGR="Magisk"
else
  ROOT_MGR="Unknown"
fi

# Detect active mount metamodule on KernelSU / APatch
HAS_META=0
META_NAME="Native"
if [ "$ROOT_MGR" = "KernelSU" ] || [ "$ROOT_MGR" = "APatch" ]; then
  META_NAME="None"
  for prop in /data/adb/modules/*/module.prop; do
    [ -f "$prop" ] || continue
    moddir=${prop%/*}
    [ -f "$moddir/disable" ] && continue
    [ -f "$moddir/remove" ] && continue
    IS_META=0
    if grep -qE '^metamodule=(1|true)$' "$prop" 2>/dev/null; then
      IS_META=1
    else
      case "${moddir##*/}" in
        *meta-overlayfs*|*magic_mount*|*hybrid_mount*|*mountify*)
          IS_META=1
          ;;
      esac
    fi
    if [ "$IS_META" -eq 1 ]; then
      HAS_META=1
      META_NAME=$(sed -n 's/^name=//p' "$prop" 2>/dev/null | head -n 1)
      [ -z "$META_NAME" ] && META_NAME="${moddir##*/}"
      break
    fi
  done
fi

# Select ABI binary and Zygisk loader ABIs
case "$ARCH" in
  arm64)
    ABI_NAME="arm64-v8a"
    LOADER_SECONDARY="armeabi-v7a"
    ;;
  arm)
    ABI_NAME="armeabi-v7a"
    LOADER_SECONDARY=""
    ;;
  x64)
    ABI_NAME="x86_64"
    LOADER_SECONDARY="x86"
    ;;
  x86)
    ABI_NAME="x86"
    LOADER_SECONDARY=""
    ;;
  *)
    abort "! Unsupported arch: $ARCH"
    ;;
esac

MOD_VER=$(sed -n 's/^version=//p' "$MODPATH/module.prop" 2>/dev/null | head -n 1)
[ -z "$MOD_VER" ] && MOD_VER="v1.0.0"

ui_print ""
ui_print "----------------------------------"
ui_print "  Moji Android Font Changer"
ui_print "  $MOD_VER by rxuzen"
ui_print "----------------------------------"
ui_print "  Root     : $ROOT_MGR (API $API)"
ui_print "  Mount    : $META_NAME"
ui_print "  Arch     : $ABI_NAME"

if [ "$ROOT_MGR" = "KernelSU" ] || [ "$ROOT_MGR" = "APatch" ]; then
  if [ "$HAS_META" -eq 0 ]; then
    ui_print "  Warning  : No metamodule found"
    ui_print "             Install meta-overlayfs"
  fi
fi

BIN_SRC="$MODPATH/bin/$ABI_NAME/font-engine"
if [ -f "$BIN_SRC" ]; then
  cp -f "$BIN_SRC" "$MODPATH/bin/font-engine" || abort "! Failed to install engine binary."
fi
rm -rf "$MODPATH/bin/arm64-v8a" "$MODPATH/bin/armeabi-v7a" "$MODPATH/bin/x86_64" "$MODPATH/bin/x86"
[ -f "$MODPATH/bin/font-engine" ] || abort "! Missing binary for $ABI_NAME."

# Install bundled Zygisk FontLoader (pure C11, zero-hook, instant dlclose)
LOADER_ABIS=""
install_loader_so() {
  ABI="$1"
  SRC_SO="$MODPATH/lib/$ABI/libfontloader.so"
  SRC_SUM="$MODPATH/lib/$ABI/libfontloader.so.sha256sum"
  DEST_SO="$MODPATH/zygisk/$ABI.so"
  [ -f "$SRC_SO" ] || return 0
  if [ -f "$SRC_SUM" ]; then
    EXPECTED=$(tr -d ' \r\n' < "$SRC_SUM")
    ACTUAL=$(sha256sum "$SRC_SO" 2>/dev/null | awk '{print $1}')
    if [ -n "$EXPECTED" ] && [ -n "$ACTUAL" ] && [ "$EXPECTED" != "$ACTUAL" ]; then
      abort "! Checksum failed: $ABI loader."
    fi
  fi
  mkdir -p "$MODPATH/zygisk"
  mv -f "$SRC_SO" "$DEST_SO" || abort "! Failed to install $ABI loader."
  if [ -z "$LOADER_ABIS" ]; then
    LOADER_ABIS="$ABI"
  else
    LOADER_ABIS="$LOADER_ABIS, $ABI"
  fi
}

if [ -d "$MODPATH/lib" ]; then
  if [ "$API" -ge 31 ]; then
    install_loader_so "$ABI_NAME"
    if [ "$IS64BIT" = "true" ] && [ -n "$LOADER_SECONDARY" ]; then
      install_loader_so "$LOADER_SECONDARY"
    fi
    if [ -n "$LOADER_ABIS" ]; then
      ui_print "  Loader   : $LOADER_ABIS"
    fi
  else
    ui_print "  Loader   : Skipped (API < 31)"
  fi
  rm -rf "$MODPATH/lib"
fi

# Initialize root-only runtime state directory and user-visible /sdcard/Moji workspace
STATE_DIR="/data/adb/font_engine"
mkdir -p "$STATE_DIR/profiles" "$STATE_DIR/backup" "$STATE_DIR/logs"
chmod 0700 "$STATE_DIR"

MOJI_DIR="/sdcard/Moji"
mkdir -p "$MOJI_DIR/Sans" "$MOJI_DIR/Serif" "$MOJI_DIR/Mono" "$MOJI_DIR/Backup" 2>/dev/null || true

if [ ! -f "$STATE_DIR/watchdog.state" ]; then
  cat > "$STATE_DIR/watchdog.state" <<'EOF'
WATCHDOG_ENABLED=1
BOOT_FAILS=0
SYSUI_CRASHES=0
MAX_BOOT_FAILS=3
MAX_SYSUI_CRASHES=4
SYSUI_WINDOW_SECS=90
AUTO_REBOOT_ON_SYSUI_LOOP=1
LAST_GOOD_BOOT=0
EOF
  chmod 0600 "$STATE_DIR/watchdog.state"
fi

if [ ! -f "$STATE_DIR/config.toml" ] && [ -f "$MODPATH/default_config.toml" ]; then
  cp -f "$MODPATH/default_config.toml" "$STATE_DIR/config.toml"
  chmod 0600 "$STATE_DIR/config.toml"
fi

if [ ! -f "$STATE_DIR/loader.conf" ]; then
  cat > "$STATE_DIR/loader.conf" <<'EOF'
# Moji Font Loader configuration
enabled=1
mode=all
EOF
  chmod 0600 "$STATE_DIR/loader.conf"
fi

# Retire legacy standalone font_loader module so two loaders never run together
if [ -d /data/adb/modules/font_loader ] && [ ! -f /data/adb/modules/font_loader/remove ]; then
  : > /data/adb/modules/font_loader/remove
  ui_print "  Cleanup  : Legacy loader removed"
fi

# Set permissions before running engine
set_perm_recursive "$MODPATH" 0 0 0755 0644
set_perm "$MODPATH/bin/font-engine" 0 2000 0755

# Clear any previous tripped marker on explicit reinstall/upgrade
rm -f "$STATE_DIR/watchdog.tripped" "$STATE_DIR/.autoreboot_once"

# Preserve existing font overlay on module upgrade when ZIP has no bundled fonts
OLD_MOD="/data/adb/modules/font_engine"
OVERLAY_STATE="Ready (use WebUI)"
if [ ! -d "$MODPATH/system/fonts" ] && [ ! -d "$MODPATH/system/product/fonts" ] && [ ! -d "$MODPATH/product/fonts" ]; then
  PRESERVED=""
  if [ -d "$OLD_MOD/system" ]; then
    cp -af "$OLD_MOD/system" "$MODPATH/system" && PRESERVED="/system"
  fi
  if [ -d "$OLD_MOD/product" ]; then
    if cp -af "$OLD_MOD/product" "$MODPATH/product"; then
      if [ -z "$PRESERVED" ]; then
        PRESERVED="/product"
      else
        PRESERVED="$PRESERVED, /product"
      fi
    fi
  fi
  [ -n "$PRESERVED" ] && OVERLAY_STATE="Preserved ($PRESERVED)"
else
  OVERLAY_STATE="Bundled in ZIP"
fi

# On KernelSU/APatch with a metamodule, relocate system/product -> product
if [ "$HAS_META" = "1" ] && [ -d "$MODPATH/system/product" ] && [ ! -d "$MODPATH/product" ]; then
  mv "$MODPATH/system/product" "$MODPATH/product"
fi

# Refresh preload.list or apply staged fonts
PRELOAD_COUNT=0
if [ -d "$MODPATH/system/fonts" ] || [ -d "$MODPATH/system/product/fonts" ] || [ -d "$MODPATH/product/fonts" ]; then
  : > "$STATE_DIR/preload.list"
  for f in "$MODPATH/system/fonts/"*.ttf "$MODPATH/system/fonts/"*.otf "$MODPATH/system/fonts/"*.ttc; do
    [ -f "$f" ] && printf '/system/fonts/%s\n' "${f##*/}" >> "$STATE_DIR/preload.list"
  done
  for f in "$MODPATH/system/product/fonts/"*.ttf "$MODPATH/system/product/fonts/"*.otf "$MODPATH/system/product/fonts/"*.ttc \
           "$MODPATH/product/fonts/"*.ttf "$MODPATH/product/fonts/"*.otf "$MODPATH/product/fonts/"*.ttc; do
    [ -f "$f" ] && printf '/product/fonts/%s\n' "${f##*/}" >> "$STATE_DIR/preload.list"
  done
  PRELOAD_COUNT=$(wc -l < "$STATE_DIR/preload.list" 2>/dev/null | tr -d ' ')
elif [ -d "$STATE_DIR/staged" ] || [ -d "/data/local/tmp/font_engine_debug" ]; then
  SRC_DIR="$STATE_DIR/staged"
  [ -d "$SRC_DIR" ] || SRC_DIR="/data/local/tmp/font_engine_debug"
  if "$MODPATH/bin/font-engine" apply \
      --config "$STATE_DIR/config.toml" \
      --source "$SRC_DIR" \
      --module-dir "$MODPATH" \
      --state-dir "$STATE_DIR" >/dev/null 2>&1; then
    OVERLAY_STATE="Applied (staged)"
    PRELOAD_COUNT=$(wc -l < "$STATE_DIR/preload.list" 2>/dev/null | tr -d ' ')
  else
    OVERLAY_STATE="Apply failed (see log)"
  fi
else
  : > "$STATE_DIR/preload.list"
fi

# Preserve SELinux labels (critical for Android 16/17 font_fallback.xml & meta-overlayfs)
copy_selinux_ctx() {
  REF="$1"
  DST="$2"
  FALLBACK="$3"
  [ -f "$DST" ] || return 0
  CTX=""
  if [ -f "$REF" ]; then
    CTX=$(ls -Z "$REF" 2>/dev/null | awk '{print $1}')
  fi
  case "$CTX" in
    u:object_r:*:s0*) ;;
    *) CTX="$FALLBACK" ;;
  esac
  chcon "$CTX" "$DST" 2>/dev/null || true
}

for part in system product; do
  if [ -d "$MODPATH/$part" ]; then
    chcon -R u:object_r:system_file:s0 "$MODPATH/$part" 2>/dev/null || true
  fi
done
copy_selinux_ctx "/system/etc/font_fallback.xml" "$MODPATH/system/etc/font_fallback.xml" "u:object_r:system_font_fallback_file:s0"
copy_selinux_ctx "/product/etc/fonts_customization.xml" "$MODPATH/product/etc/fonts_customization.xml" "u:object_r:system_file:s0"
copy_selinux_ctx "/product/etc/fonts_customization.xml" "$MODPATH/system/product/etc/fonts_customization.xml" "u:object_r:system_file:s0"

ui_print "  Overlay  : $OVERLAY_STATE"
if [ "${PRELOAD_COUNT:-0}" -gt 0 ] 2>/dev/null; then
  ui_print "  Preload  : $PRELOAD_COUNT font(s) indexed"
fi
if [ -f "$MODPATH/webroot/index.html" ]; then
  ui_print "  WebUI    : Included"
fi
if [ -d "$MOJI_DIR" ]; then
  ui_print "  Folder   : /sdcard/Moji"
fi
ui_print "  Watchdog : Enabled"
ui_print "----------------------------------"
ui_print "  Install complete. Reboot now."
ui_print "  Open WebUI in $ROOT_MGR."
ui_print "----------------------------------"
ui_print ""
