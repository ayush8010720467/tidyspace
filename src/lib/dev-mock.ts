// Dev-only stand-in for the Rust backend, so the UI can be previewed in a plain browser
// (`pnpm dev`, then open http://localhost:1420). Never bundled into the app: it's only
// imported when `import.meta.env.DEV` and the page isn't running inside Tauri.
import { mockIPC } from "@tauri-apps/api/mocks";
import type { Category, DirListing, ScanEvent, ScanSummary, TreeNode } from "./api";

const GB = 1e9;
const now = Math.floor(Date.now() / 1000);
const day = 86400;

const categories: [Category, number, number][] = [
  ["apps", 18.7, 120_000],
  ["documents", 15.5, 84_000],
  ["downloads", 14.6, 2_100],
  ["media", 0.03, 140],
  ["developer", 33.3, 1_310_000],
  ["caches", 11.7, 260_000],
  ["mailBackups", 0, 0],
  ["trash", 0, 0],
  ["other", 53.0, 216_000],
];

const summary: ScanSummary = {
  id: 1,
  startedAt: now - 3600,
  finishedAt: now - 3570,
  totalBytes: categories.reduce((s, c) => s + c[1] * GB, 0),
  files: 1_993_064,
  dirs: 330_182,
  denied: 120,
  categories: categories.map(([category, gb, files]) => ({ category, bytes: gb * GB, files })),
};

const dir = (id: number, name: string, gb: number, category: Category, files = 1000, ago = 30): TreeNode => ({
  kind: "dir", id, name, bytes: gb * GB, files, category, lastUsed: now - ago * day,
});
const file = (id: number, name: string, gb: number, category: Category, ago: number): TreeNode => ({
  kind: "file", id, name, bytes: gb * GB, files: 1, category, lastUsed: now - ago * day,
});

const listings: Record<string, DirListing> = {
  null: {
    path: [], fullPath: null, bytes: 146.8 * GB,
    children: [dir(0, "/Users/you", 128.1, "other", 1_873_000), dir(1, "/Applications", 18.7, "apps", 120_000)],
  },
  0: {
    path: [{ id: 0, name: "/Users/you" }], fullPath: "/Users/you", bytes: 128.1 * GB,
    children: [
      dir(10, "Library", 61.2, "other", 410_000, 1),
      dir(11, "Projects", 22.4, "developer", 1_100_000, 2),
      dir(12, "Documents", 15.5, "documents", 84_000, 5),
      dir(13, "Downloads", 14.6, "downloads", 2_100, 1),
      dir(14, ".cargo", 6.1, "developer", 90_000, 3),
      dir(15, ".npm", 4.8, "developer", 120_000, 12),
      dir(16, "Desktop", 2.3, "documents", 300, 9),
      { kind: "smallFiles", id: null, name: "38 smaller files", bytes: 0.4 * GB, files: 38, category: "other", lastUsed: null },
      { kind: "rest", id: null, name: "24 more items", bytes: 0.8 * GB, files: 4000, category: "other", lastUsed: null },
    ],
  },
  13: {
    path: [{ id: 0, name: "/Users/you" }, { id: 13, name: "Downloads" }], fullPath: "/Users/you/Downloads", bytes: 14.6 * GB,
    children: [
      file(100, "ubuntu-24.04-desktop-amd64.iso", 6.1, "downloads", 210),
      file(101, "Xcode_16.xip", 3.4, "downloads", 340),
      dir(102, "old-photos-export", 2.2, "downloads", 900, 400),
      file(103, "DaVinci_Resolve.dmg", 1.6, "downloads", 95),
      file(104, "screen-recording.mov", 0.7, "downloads", 12),
      { kind: "smallFiles", id: null, name: "1,190 smaller files", bytes: 0.6 * GB, files: 1190, category: "downloads", lastUsed: null },
    ],
  },
};

export function installDevMock() {
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "volume_info":
        return { total: 250.7 * GB, used: 218.3 * GB, available: 30.2 * GB, purgeable: 2.2 * GB };
      case "latest_scan":
        return summary;
      case "dir_children":
        return listings[String(a.dir)] ?? { ...listings[13], path: [], children: listings[13].children.slice(0, 3) };
      case "start_scan": {
        const send = (a.onEvent as { onmessage: (e: ScanEvent) => void }).onmessage;
        let files = 0;
        const t = setInterval(() => {
          files += 180_000;
          send({ kind: "progress", files, dirs: files / 6, bytes: files * 70_000, current: `/Users/you/Library/Caches/com.example.app/data/${files}` });
          if (files > 1_900_000) {
            clearInterval(t);
            send({ kind: "done", summary });
          }
        }, 250);
        return null;
      }
      default:
        return null;
    }
  });
}
