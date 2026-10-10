#!/usr/bin/env bash
# Installs the current release build to /Applications so there is exactly one TidySpace,
# at a stable path (macOS grants Full Disk Access per app copy). Quits running copies first.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
build="$root/target/release/bundle/macos/TidySpace.app"
[[ -d "$build" ]] || { echo "Build first: pnpm tauri build" >&2; exit 1; }

pkill -TERM -f "TidySpace.app/Contents/MacOS/tidyspace" 2>/dev/null && sleep 1 || true
rm -rf /Applications/TidySpace.app
cp -R "$build" /Applications/TidySpace.app
echo "Installed $(stat -f %Sm /Applications/TidySpace.app/Contents/MacOS/tidyspace) build to /Applications/TidySpace.app"
open /Applications/TidySpace.app
