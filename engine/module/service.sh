#!/system/bin/sh
# Moji Font Engine — Stage 2 boot-completion & SystemUI crash-loop watchdog
# Protects against broken mount modules (e.g. Hybrid Mount) crash-looping SystemUI.

MODDIR=${0%/*}
STATE_DIR="/data/adb/font_engine"
STATE_FILE="$STATE_DIR/watchdog.state"
TRIPPED_FILE="$STATE_DIR/watchdog.tripped"
GMS_BACKUP="$STATE_DIR/backup/gms_state.txt"
GMS_FLAG="$STATE_DIR/gms_guard.enabled"
AUTOREBOOT_MARKER="$STATE_DIR/.autoreboot_once"
LOG_FILE="$MODDIR/module.log"

mkdir -p "$STATE_DIR/backup" "$STATE_DIR/logs"

WATCHDOG_ENABLED=1
BOOT_FAILS=0
SYSUI_CRASHES=0
MAX_BOOT_FAILS=3
MAX_SYSUI_CRASHES=4
SYSUI_WINDOW_SECS=90
AUTO_REBOOT_ON_SYSUI_LOOP=1
LAST_GOOD_BOOT=0

[ -f "$STATE_FILE" ] && . "$STATE_FILE" 2>/dev/null

save_state() {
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
}

restore_gms() {
  [ -f "$GMS_BACKUP" ] || return 0
  while IFS='=' read -r comp orig; do
    [ -n "$comp" ] || continue
    if [ "$orig" = "enabled" ]; then
      pm enable "$comp" >/dev/null 2>&1
    fi
  done < "$GMS_BACKUP"
}

trip_watchdog() {
  REASON="$1"
  COUNT="$2"
  touch "$MODDIR/disable"
  restore_gms
  EXCERPT=$(logcat -d -b crash -t 35 2>/dev/null | head -n 35)
  {
    printf 'reason=%s\n' "$REASON"
    printf 'crashes=%s\n' "$COUNT"
    printf 'timestamp=%s\n' "$(date +%s 2>/dev/null || echo 0)"
    printf 'log_excerpt<<EOF\n%s\nEOF\n' "$EXCERPT"
  } > "$TRIPPED_FILE"
  printf '[%s] WATCHDOG TRIPPED reason=%s count=%s -> module disabled\n' \
    "$(date 2>/dev/null)" "$REASON" "$COUNT" >> "$LOG_FILE"
  BOOT_FAILS=0
  SYSUI_CRASHES="$COUNT"
  save_state
}

# If already disabled by Stage 1 watchdog, skip active work.
[ -f "$MODDIR/disable" ] && exit 0

# Stage A: Wait for Android boot completion (max 180s = 36 * 5s)
i=0
until [ "$(getprop sys.boot_completed)" = "1" ]; do
  i=$((i + 1))
  if [ "$i" -gt 36 ]; then
    if [ "$WATCHDOG_ENABLED" = "1" ]; then
      trip_watchdog "boot_timeout" "$i"
    fi
    exit 0
  fi
  sleep 5
done

append_log() {
  printf '%s\n' "$1" >> "$LOG_FILE"
  if [ -f "$LOG_FILE" ]; then
    LINES=$(wc -l < "$LOG_FILE" 2>/dev/null || echo 0)
    if [ "$LINES" -gt 250 ]; then
      tail -n 200 "$LOG_FILE" > "$LOG_FILE.tmp" 2>/dev/null && mv -f "$LOG_FILE.tmp" "$LOG_FILE"
    fi
  fi
}

printf '[%s] boot_completed=1; starting SystemUI watchdog (%ss window)\n' \
  "$(date 2>/dev/null)" "$SYSUI_WINDOW_SECS" >> "$LOG_FILE"

# Stage B: Monitor com.android.systemui stability against Hybrid Mount / XML crash loops
if [ "$WATCHDOG_ENABLED" = "1" ]; then
  MAX_LOOPS=$((SYSUI_WINDOW_SECS / 3))
  [ "$MAX_LOOPS" -lt 10 ] && MAX_LOOPS=10
  PREV_PID=""
  CRASHES=0
  DEAD_TICKS=0
  STABLE_TICKS=0
  TICK=0

  while [ "$TICK" -lt "$MAX_LOOPS" ]; do
    TICK=$((TICK + 1))
    CUR_PID=$(pidof com.android.systemui 2>/dev/null | awk '{print $1}')
    if [ -z "$CUR_PID" ]; then
      DEAD_TICKS=$((DEAD_TICKS + 1))
      STABLE_TICKS=0
      if [ -n "$PREV_PID" ]; then
        CRASHES=$((CRASHES + 1))
        PREV_PID=""
        printf '[watchdog] SystemUI died (crash #%s)\n' "$CRASHES" >> "$LOG_FILE"
      fi
    else
      DEAD_TICKS=0
      if [ -z "$PREV_PID" ]; then
        PREV_PID="$CUR_PID"
        STABLE_TICKS=1
      elif [ "$CUR_PID" != "$PREV_PID" ]; then
        CRASHES=$((CRASHES + 1))
        PREV_PID="$CUR_PID"
        STABLE_TICKS=0
        printf '[watchdog] SystemUI PID changed (crash #%s, new pid=%s)\n' \
          "$CRASHES" "$CUR_PID" >> "$LOG_FILE"
      else
        STABLE_TICKS=$((STABLE_TICKS + 1))
      fi
    fi

    if [ "$CRASHES" -ge "$MAX_SYSUI_CRASHES" ] || [ "$DEAD_TICKS" -ge 10 ]; then
      trip_watchdog "systemui_crash_loop" "$CRASHES"
      if [ "$AUTO_REBOOT_ON_SYSUI_LOOP" = "1" ] && [ ! -f "$AUTOREBOOT_MARKER" ]; then
        touch "$AUTOREBOOT_MARKER"
        sync
        printf '[watchdog] auto-rebooting to restore stock fonts\n' >> "$LOG_FILE"
        svc power reboot 2>/dev/null || reboot 2>/dev/null
      fi
      exit 0
    fi

    # Healthy once SystemUI holds one stable PID for 30 continuous seconds
    if [ "$STABLE_TICKS" -ge 10 ]; then
      break
    fi
    sleep 3
  done
fi

# Boot and SystemUI verified healthy: reset counters and clear autoreboot guard
BOOT_FAILS=0
SYSUI_CRASHES=0
LAST_GOOD_BOOT=$(date +%s 2>/dev/null || echo 0)
rm -f "$AUTOREBOOT_MARKER"
save_state
append_log "[$(date 2>/dev/null)] healthy boot recorded"

# Stage C: Reversible GMS FontsProvider guard (works across AOSP, Pixel, and OneUI)
GMS_EMOJI_FLAG="$STATE_DIR/custom_emoji.enabled"
if [ -f "$GMS_FLAG" ] && [ "$(cat "$GMS_FLAG" 2>/dev/null)" = "1" ] && [ ! -f "$TRIPPED_FILE" ]; then
  GMS1="com.google.android.gms/com.google.android.gms.fonts.provider.FontsProvider"
  GMS2="com.google.android.gms/com.google.android.gms.fonts.update.UpdateSchedulerService"

  if [ ! -f "$GMS_BACKUP" ]; then
    : > "$GMS_BACKUP"
    DUMP=$(dumpsys package com.google.android.gms 2>/dev/null)
    USER0_BLOCK=$(printf '%s\n' "$DUMP" | sed -n '/User 0:/,/User [1-9]/p')
    [ -n "$USER0_BLOCK" ] || USER0_BLOCK="$DUMP"
    DISABLED_BLOCK=$(printf '%s\n' "$USER0_BLOCK" | sed -n '/disabledComponents:/,/:/p')
    for comp in "$GMS1" "$GMS2"; do
      short=${comp#*/}
      if printf '%s\n' "$DISABLED_BLOCK" | grep -qF "$short"; then
        printf '%s=disabled\n' "$comp" >> "$GMS_BACKUP"
      else
        printf '%s=enabled\n' "$comp" >> "$GMS_BACKUP"
      fi
    done
    chmod 0600 "$GMS_BACKUP"
  fi

  pm disable "$GMS1" >/dev/null 2>&1
  pm disable "$GMS2" >/dev/null 2>&1
  for otdir in /data/user/*/com.google.android.gms/files/fonts/opentype; do
    [ -d "$otdir" ] || continue
    rm -f "$otdir"/Google_Sans* "$otdir"/Product_Sans* 2>/dev/null
    if [ -f "$GMS_EMOJI_FLAG" ] && [ "$(cat "$GMS_EMOJI_FLAG" 2>/dev/null)" = "1" ]; then
      rm -f "$otdir"/Noto_COLR_Emoji_Compat* 2>/dev/null
    fi
  done
  printf '[%s] GMS font provider guard applied (reversible)\n' "$(date 2>/dev/null)" >> "$LOG_FILE"
fi
