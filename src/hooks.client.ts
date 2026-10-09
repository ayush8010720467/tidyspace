// In a plain browser during development, stand in for the Rust backend (see lib/dev-mock.ts).
export async function init() {
  const inTauri = "__TAURI_INTERNALS__" in window;
  if (import.meta.env.DEV && !inTauri) {
    (await import("$lib/dev-mock")).installDevMock();
  }
}
