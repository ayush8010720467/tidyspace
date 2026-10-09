import { fullDiskAccess, getSettings, setSettings, type Settings } from "./api";

/** Preferences and Full Disk Access status, shared by every page. */
class SettingsStore {
  value = $state<Settings | null>(null);
  fda = $state<boolean | null>(null);

  async load() {
    [this.value, this.fda] = await Promise.all([getSettings(), fullDiskAccess()]);
  }

  async update(patch: Partial<Settings>) {
    if (!this.value) return;
    const next = { ...this.value, ...patch };
    this.value = next;
    await setSettings(next);
  }

  async recheckAccess() {
    this.fda = await fullDiskAccess();
    return this.fda;
  }
}

export const settings = new SettingsStore();
