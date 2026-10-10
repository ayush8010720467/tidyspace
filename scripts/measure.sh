#!/usr/bin/env bash
# Checks a release build against the footprint budget in the plan.
# Usage: scripts/measure.sh [idle-seconds]   (run after `pnpm tauri build`)
set -euo pipefail

IDLE_SECS="${1:-20}"
DMG_BUDGET_MB=15
APP_BUDGET_MB=40
# Window open, page showing real scan data: app (~38 MB incl. menu bar + monitor) plus
# WebKit's page, GPU and network processes (~40-50 MB, GPU surfaces vary run to run).
# TidySpace idles in the menu bar with the window closed; that's the < 60 MB target below.
RAM_BUDGET_MB=100

root="$(cd "$(dirname "$0")/.." && pwd)"
bundle="$root/target/release/bundle"
app="$bundle/macos/TidySpace.app"
dmg="$(ls "$bundle"/dmg/*.dmg 2>/dev/null | head -1 || true)"

[[ -d "$app" ]] || { echo "No app bundle at $app; run 'pnpm tauri build' first." >&2; exit 1; }

# Quit a launched copy: politely, then for sure (some builds ignore SIGTERM).
stop() {
  kill -TERM "$1" 2>/dev/null || true
  for _ in 1 2 3 4 5 6; do kill -0 "$1" 2>/dev/null || return 0; sleep 0.5; done
  kill -KILL "$1" 2>/dev/null || true
  wait "$1" 2>/dev/null || true
}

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

# TidySpace allows one running copy, so a running app would swallow our launches.
# Quit it for the measurement and reopen it afterwards.
running_app="$(pgrep -f 'TidySpace.app/Contents/MacOS/tidyspace' | head -1 || true)"
if [[ -n "$running_app" ]]; then
  running_path="$(ps -o command= -p "$running_app" | sed 's|/Contents/MacOS/tidyspace.*||')"
  stop "$running_app"
  reopen() { open "$running_path" 2>/dev/null || true; }
else
  reopen() { :; }
fi

# The first launch of a new build carries macOS's one-time checks (+30-40 MB in the app
# process), so warm up once before measuring.
"$app/Contents/MacOS/tidyspace" &
warm=$!
sleep 8
stop "$warm"

# Menu bar only (window closed), with the background recorders running: memory and CPU.
MENU_BAR_BUDGET_MB=20
MENU_BAR_CPU_BUDGET=0.5
cpu_secs() { ps -o cputime= -p "$1" | awk -F: '{ s = 0; for (i = 1; i <= NF; i++) s = s * 60 + $i; print s }'; }
"$app/Contents/MacOS/tidyspace" --background &
bg=$!
# Let start-up work finish (first framework loads, naming servers, permission import):
# the budget is for steady-state idle.
sleep 45
cpu0=$(cpu_secs "$bg")
sleep "$IDLE_SECS"
cpu1=$(cpu_secs "$bg")
bg_mb=$(footprint -p "$bg" 2>/dev/null | awk '/phys_footprint:/ { v = $2; if ($3 ~ /^G/) v *= 1024; else if ($3 ~ /^K/) v /= 1024; printf "%.1f", v; exit }')
stop "$bg"
check "Menu bar only" "${bg_mb:-999}" "$MENU_BAR_BUDGET_MB"
cpu_pct=$(awk "BEGIN { printf \"%.2f\", ($cpu1 - $cpu0) / $IDLE_SECS * 100 }")
status="ok"; awk "BEGIN { exit !($cpu_pct > $MENU_BAR_CPU_BUDGET) }" && { status="OVER BUDGET"; fail=1; }
printf "%-18s %8s %%   (budget %s %%)  %s\n" "Menu bar CPU" "$cpu_pct" "$MENU_BAR_CPU_BUDGET" "$status"

# Window open. WebKit's helper processes (WebContent, Networking, GPU) are XPC services spawned by
# launchd, so attribute them by diffing the WebKit pids that exist before and after launch.
webkit_pids() { pgrep -f 'com.apple.WebKit' | sort || true; }
before="$(webkit_pids)"

"$app/Contents/MacOS/tidyspace" &
pid=$!
trap 'stop "$pid"; reopen' EXIT
# Identify our helpers soon after launch, at most one of each kind, so WebKit processes
# that other apps start during the idle period aren't counted as ours.
sleep 5
new_pids=""
for kind in WebContent GPU Networking; do
  p="$(comm -13 <(echo "$before") <(webkit_pids) | while read -r q; do
    ps -o command= -p "$q" | grep -q "WebKit.$kind" && echo "$q"; done | head -1 || true)"
  new_pids="$new_pids $p"
done
sleep "$IDLE_SECS"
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
