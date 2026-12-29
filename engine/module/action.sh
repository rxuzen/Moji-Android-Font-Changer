#!/system/bin/sh
MODDIR=${0%/*}
STATE_DIR="/data/adb/font_engine"
CFG="$STATE_DIR/config.toml"
TRIPPED_FILE="$STATE_DIR/watchdog.tripped"
BIN="$MODDIR/bin/font-engine"
MOJI_DIR="/sdcard/Moji"

echo "----------------------------------"
echo "  Moji Android Font Changer"
echo "----------------------------------"
if [ -f "$TRIPPED_FILE" ]; then
  echo "  State : Watchdog tripped"
  cat "$TRIPPED_FILE"
  echo ""
  echo "  Open WebUI or run:"
  echo "  $BIN watchdog clear"
  echo "----------------------------------"
  exit 0
fi

if [ ! -x "$BIN" ]; then
  echo "  Error : Engine binary missing"
  echo "----------------------------------"
  exit 1
fi

has_font_files() {
  dir="$1"
  depth="$2"
  [ -d "$dir" ] || return 1
  find "$dir" -maxdepth "$depth" -type f \
    \( -iname "*.ttf" -o -iname "*.otf" -o -iname "*.ttc" -o -iname "*.zip" \) 2>/dev/null \
    | grep -q .
}

# Create a default config from /sdcard/Moji folders if none exists yet.
mkdir -p "$STATE_DIR" "$MOJI_DIR/Sans/Static" "$MOJI_DIR/Serif/Static" "$MOJI_DIR/Mono/Static" "$MOJI_DIR/Backup" 2>/dev/null || true
if [ ! -f "$CFG" ]; then
  {
    printf 'schema_version = 1\nprofile_name = "Moji Folders"\n\n'
    printf '[processing]\nline_height = 1.00\notl_features = []\nnormalize_vf_defaults = true\nbold_text = false\nttc_spoof = false\n\n'
    for pair in "sans_serif:Sans" "serif:Serif" "monospace:Mono"; do
      key=${pair%%:*}
      sub=${pair#*:}
      dir="$MOJI_DIR/$sub"
      static_dir="$dir/Static"
      if has_font_files "$dir" 1; then
        printf '[families.%s]\nenabled = true\nsource = "%s"\nprefer_static = false\n\n' "$key" "$dir"
      elif has_font_files "$static_dir" 2; then
        printf '[families.%s]\nenabled = true\nsource = "%s"\nprefer_static = true\n\n' "$key" "$static_dir"
      else
        printf '[families.%s]\nenabled = false\n\n' "$key"
      fi
    done
  } > "$CFG"
  chmod 0600 "$CFG"
fi

echo "  Applying fonts from config..."
if "$BIN" apply --config "$CFG"; then
  echo "  Done  : Reboot to finish"
else
  echo "  Error : Apply failed"
fi
echo ""
"$BIN" doctor
echo "----------------------------------"
