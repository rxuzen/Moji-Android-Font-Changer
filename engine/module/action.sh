#!/system/bin/sh
MODDIR=${0%/*}
STATE_DIR="/data/adb/font_engine"
TRIPPED_FILE="$STATE_DIR/watchdog.tripped"
BIN="$MODDIR/bin/font-engine"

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

if [ -x "$BIN" ]; then
  "$BIN" doctor
else
  echo "  Error : Engine binary missing"
fi
echo "----------------------------------"
