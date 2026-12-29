#!/system/bin/sh
# Stage 1 boot watchdog: no setprop, sleep, or network.

MODDIR=${0%/*}
STATE_DIR="/data/adb/font_engine"
STATE_FILE="$STATE_DIR/watchdog.state"
TRIPPED_FILE="$STATE_DIR/watchdog.tripped"
LOG_FILE="$MODDIR/module.log"

[ -f "$MODDIR/disable" ] && exit 0

# Fix overlay modes before mount (0755 dirs, 0644 files).
for part in system product; do
  [ -d "$MODDIR/$part" ] && chmod -R u=rwX,go=rX "$MODDIR/$part" 2>/dev/null
done

[ -f "$STATE_FILE" ] || exit 0

WATCHDOG_ENABLED=1
BOOT_FAILS=0
SYSUI_CRASHES=0
MAX_BOOT_FAILS=3
MAX_SYSUI_CRASHES=4
SYSUI_WINDOW_SECS=90
AUTO_REBOOT_ON_SYSUI_LOOP=1
LAST_GOOD_BOOT=0

. "$STATE_FILE" 2>/dev/null || exit 0
[ "$WATCHDOG_ENABLED" = "1" ] || exit 0

BOOT_FAILS=$((BOOT_FAILS + 1))

if [ "$BOOT_FAILS" -ge "$MAX_BOOT_FAILS" ]; then
  touch "$MODDIR/disable"
  {
    printf 'reason=boot_loop_threshold\n'
    printf 'boot_fails=%s\n' "$BOOT_FAILS"
    printf 'max_boot_fails=%s\n' "$MAX_BOOT_FAILS"
    printf 'timestamp=%s\n' "$(date +%s 2>/dev/null || echo 0)"
  } > "$TRIPPED_FILE"
  printf '[watchdog] boot_fails=%s reached threshold=%s -> module disabled\n' \
    "$BOOT_FAILS" "$MAX_BOOT_FAILS" >> "$LOG_FILE"
  BOOT_FAILS=0
fi

TMP_STATE="$STATE_FILE.tmp"
{
  printf 'WATCHDOG_ENABLED=%s\n' "$WATCHDOG_ENABLED"
  printf 'BOOT_FAILS=%s\n' "$BOOT_FAILS"
  printf 'SYSUI_CRASHES=%s\n' "$SYSUI_CRASHES"
  printf 'MAX_BOOT_FAILS=%s\n' "$MAX_BOOT_FAILS"
  printf 'MAX_SYSUI_CRASHES=%s\n' "$MAX_SYSUI_CRASHES"
  printf 'SYSUI_WINDOW_SECS=%s\n' "$SYSUI_WINDOW_SECS"
  printf 'AUTO_REBOOT_ON_SYSUI_LOOP=%s\n' "$AUTO_REBOOT_ON_SYSUI_LOOP"
  printf 'LAST_GOOD_BOOT=%s\n' "$LAST_GOOD_BOOT"
} > "$TMP_STATE" && mv -f "$TMP_STATE" "$STATE_FILE"
