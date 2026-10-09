import { cancelDuplicates, findDuplicates, type DupeGroup, type DupeReport } from "./api";

export interface DupeProgress {
  stage: number;
  done: number;
  total: number;
  bytesRead: number;
}

/**
 * The last duplicate search and the user's choices, kept across page switches.
 * `keep[hash]` is the path kept in each group; `selected` holds paths marked for removal.
 */
class DupeStore {
  report = $state<DupeReport | null>(null);
  progress = $state<DupeProgress | null>(null);
  running = $state(false);
  error = $state<string | null>(null);
  keep = $state<Record<string, string>>({});
  selected = $state(new Set<string>());

  async start() {
    if (this.running) return;
    this.running = true;
    this.error = null;
    this.progress = { stage: 0, done: 0, total: 0, bytesRead: 0 };
    try {
      await findDuplicates((e) => {
        switch (e.kind) {
          case "progress":
            this.progress = e;
            break;
          case "done":
            this.setReport(e.report);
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
    cancelDuplicates();
  }

  /**
   * Default choice: keep the suggested copy and remove every other one that frees
   * space. A copy that's already an APFS clone frees nothing, so it's left alone.
   */
  setReport(report: DupeReport) {
    this.report = report;
    this.keep = Object.fromEntries(report.groups.map((g) => [g.hash, g.files.find((f) => f.keep)!.path]));
    this.selected = new Set(
      report.groups.flatMap((g) => g.files.filter((f) => !f.keep && f.reclaimable > 0).map((f) => f.path)),
    );
  }

  setKeep(group: DupeGroup, path: string) {
    this.keep = { ...this.keep, [group.hash]: path };
    const next = new Set(this.selected);
    for (const f of group.files) {
      if (f.path !== path && f.reclaimable > 0) next.add(f.path);
      else next.delete(f.path);
    }
    this.selected = next;
  }

  toggle(path: string) {
    const next = new Set(this.selected);
    next.has(path) ? next.delete(path) : next.add(path);
    this.selected = next;
  }

  /** Drop files that were removed or replaced; groups left with one copy disappear. */
  forget(paths: string[]) {
    if (!this.report) return;
    const gone = new Set(paths);
    const groups = this.report.groups
      .map((g) => {
        const files = g.files.filter((f) => !gone.has(f.path));
        const keep = this.keep[g.hash];
        return { ...g, files, reclaimable: files.filter((f) => f.path !== keep).reduce((s, f) => s + f.reclaimable, 0) };
      })
      .filter((g) => g.files.length > 1 && g.reclaimable > 0);
    this.report = { ...this.report, groups, reclaimable: groups.reduce((s, g) => s + g.reclaimable, 0) };
    this.selected = new Set([...this.selected].filter((p) => !gone.has(p)));
  }

  private finish() {
    this.running = false;
    this.progress = null;
  }
}

export const dupes = new DupeStore();
