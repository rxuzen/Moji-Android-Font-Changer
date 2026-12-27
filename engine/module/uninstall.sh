#!/system/bin/sh
# Moji Font Engine — clean uninstall restoring saved GMS component states
STATE_DIR="/data/adb/font_engine"
GMS_BACKUP="$STATE_DIR/backup/gms_state.txt"

if [ -f "$GMS_BACKUP" ]; then
  while IFS='=' read -r comp orig; do
    [ -n "$comp" ] || continue
    if [ "$orig" = "enabled" ]; then
      pm enable "$comp" >/dev/null 2>&1
    fi
  done < "$GMS_BACKUP"
  rm -f "$GMS_BACKUP"
fi

rm -f "$STATE_DIR/preload.list" "$STATE_DIR/gms_guard.enabled" "$STATE_DIR/custom_emoji.enabled" "$STATE_DIR/.autoreboot_once" "$STATE_DIR/loader_boot_fails"

if [ -f "$STATE_DIR/.purge_on_uninstall" ]; then
  rm -rf "$STATE_DIR"
fi
