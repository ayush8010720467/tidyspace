# TidySpace

Free up disk space and memory on your Mac. Tauri 2 + Rust core + Svelte 5.

```
crates/core/   platform-agnostic engine (scanner, index, rules); macOS calls behind `PlatformApi`
crates/core/rules/cleanup.json   known caches & leftovers with a risk level (data, not code)
src-tauri/     Tauri shell: window, tray, the command surface the UI calls
src/           Svelte 5 UI
scripts/       measure.sh: checks a release build against the footprint budget
```

## Develop

The UI can also be previewed in a plain browser: `pnpm dev`, then open http://localhost:1420.
A dev-only mock (`src/lib/dev-mock.ts`) stands in for the Rust backend there; it is never in release builds.

```sh
pnpm install
pnpm tauri dev          # run with hot reload
cargo test --workspace  # Rust tests
pnpm check              # Svelte/TS type check
```

## Release build + footprint check

```sh
pnpm tauri build        # target/release/bundle/{macos,dmg}
pnpm measure            # DMG < 15 MB, app < 40 MB, idle RAM with window open (incl. WebKit) < 80 MB
```
