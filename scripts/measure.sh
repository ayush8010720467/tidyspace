#!/usr/bin/env bash
# Checks a release build against the footprint budget in the plan.
# Usage: scripts/measure.sh [idle-seconds]   (run after `pnpm tauri build`)
set -euo pipefail

IDLE_SECS="${1:-20}"
DMG_BUDGET_MB=15
APP_BUDGET_MB=40
# Window open. WebKit's GPU process alone holds ~10 MB of window surfaces at 960x640 on Retina.
# The plan's < 60 MB target is for menu-bar-only idle (window closed), measured once tray mode lands.
RAM_BUDGET_MB=80

root="$(cd "$(dirname "$0")/.." && pwd)"
bundle="$root/target/release/bundle"
app="$bundle/macos/TidySpace.app"
dmg="$(ls "$bundle"/dmg/*.dmg 2>/dev/null | head -1 || true)"

[[ -d "$app" ]] || { echo "No app bundle at $app; run 'pnpm tauri build' first." >&2; exit 1; }

mb() { awk "BEGIN { printf \"%.1f\", $1 / 1048576 }"; }
fail=0
check() { # name value_mb budget_mb
  local status="ok"
  awk "BEGIN { exit !($2 > $3) }" && { status="OVER BUDGET"; fail=1; }
  printf "%-18s %8s MB  (budget %s MB)  %s\n" "$1" "$2" "$3" "$status"
}

app_bytes=$(( $(du -sk "$app" | cut -f1) * 1024 ))
check "App bundle" "$(mb "$app_bytes")" "$APP_BUDGET_MB"
if [[ -n "$dmg" ]]; then
  check "DMG" "$(mb "$(stat -f%z "$dmg")")" "$DMG_BUDGET_MB"
fi

# WebKit's helper processes (WebContent, Networking, GPU) are XPC services spawned by
# launchd, so attribute them by diffing the WebKit pids that exist before and after launch.
webkit_pids() { pgrep -f 'com.apple.WebKit' | sort || true; }
before="$(webkit_pids)"

"$app/Contents/MacOS/tidyspace" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
sleep "$IDLE_SECS"

new_pids="$(comm -13 <(echo "$before") <(webkit_pids) | tr '\n' ' ')"
footprint_mb() { # pid... -> summed phys_footprint in MB (what Activity Monitor shows)
  local total=0 kb
  for p in "$@"; do
    kb=$(footprint -p "$p" 2>/dev/null | awk '/phys_footprint:/ {
      v = $2; u = $3; if (u ~ /^M/) v *= 1024; else if (u ~ /^G/) v *= 1048576; print int(v); exit }')
    total=$(( total + ${kb:-0} ))
  done
  awk "BEGIN { printf \"%.1f\", $total / 1024 }"
}

main_mb=$(footprint_mb "$pid")
# shellcheck disable=SC2086
helpers_mb=$(footprint_mb $new_pids)
total_mb=$(awk "BEGIN { printf \"%.1f\", $main_mb + $helpers_mb }")

echo "App process        $main_mb MB"
echo "WebKit helpers     $helpers_mb MB  (pids: ${new_pids:-none})"
check "Idle RAM (total)" "$total_mb" "$RAM_BUDGET_MB"

exit "$fail"
