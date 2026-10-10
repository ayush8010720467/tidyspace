import { cancelScan, latestScan, startScan, volumeInfo, type ScanSummary, type VolumeInfo } from "./api";

export interface ScanProgress {
  files: number;
  dirs: number;
  bytes: number;
  current: string;
}

/** App-wide scan state, shared by every page. */
class ScanStore {
  volume = $state<VolumeInfo | null>(null);
  summary = $state<ScanSummary | null>(null);
  progress = $state<ScanProgress | null>(null);
  running = $state(false);
  error = $state<string | null>(null);
  /** Bumped after every completed scan so views can refetch. */
  generation = $state(0);
  /** The first load finished (pages show placeholders until then). */
  loaded = $state(false);

  async load() {
    try {
      [this.volume, this.summary] = await Promise.all([volumeInfo(), latestScan()]);
    } catch (e) {
      this.error = String(e);
    } finally {
      this.loaded = true;
    }
  }

  /** Reload totals after something changed on disk (e.g. a cleanup). */
  async refresh() {
    await this.load();
    this.generation++;
  }

  async start() {
    if (this.running) return;
    this.running = true;
    this.error = null;
    this.progress = { files: 0, dirs: 0, bytes: 0, current: "" };
    try {
      await startScan(async (e) => {
        switch (e.kind) {
          case "progress":
            this.progress = e;
            break;
          case "done":
            this.summary = e.summary;
            this.volume = await volumeInfo().catch(() => this.volume);
            this.generation++;
            this.finish();
            break;
          case "cancelled":
            this.finish();
            break;
          case "failed":
            this.error = e.message;
            this.finish();
            break;
        }
      });
    } catch (e) {
      this.error = String(e);
      this.finish();
    }
  }

  cancel() {
    cancelScan();
  }

  private finish() {
    this.running = false;
    this.progress = null;
  }
}

export const scan = new ScanStore();
