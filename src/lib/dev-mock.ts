// Dev-only stand-in for the Rust backend, so the UI can be previewed in a plain browser
// (`pnpm dev`, then open http://localhost:1420). Never bundled into the app: it's only
// imported when `import.meta.env.DEV` and the page isn't running inside Tauri.
import { mockIPC } from "@tauri-apps/api/mocks";
import type { CandidateGroup, Category, CleanupEntry, DirListing, Risk, ScanEvent, ScanSummary, TreeNode } from "./api";

const GB = 1e9;
const now = Math.floor(Date.now() / 1000);
const day = 86400;

const categories: [Category, number, number][] = [
  ["apps", 18.7, 120_000],
  ["appData", 22.4, 180_000],
  ["documents", 14.0, 80_000],
  ["downloads", 12.8, 2_100],
  ["media", 0.03, 140],
  ["developer", 57.1, 1_400_000],
  ["caches", 21.8, 200_000],
  ["trash", 0, 0],
  ["other", 2.4, 20_000],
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

let nextId = 1000;
const group = (id: string, name: string, risk: Risk, why: string, gb: number, paths: string[], manual = false): CandidateGroup => ({
  rule: { id, name, risk, why, manual },
  bytes: gb * GB,
  itemCount: paths.length,
  items: paths.map((path, i) => ({
    id: nextId++,
    isDir: !/\.\w{2,4}$/.test(path) || path.endsWith(".app"),
    path,
    bytes: (gb * GB) / (i + 1.5),
    files: 1000,
    lastUsed: now - (i + 1) * 40 * day,
  })),
});

const candidates: CandidateGroup[] = [
  group("node-modules", "Project dependencies (node_modules)", "review", "Installed JavaScript packages. Reinstall with npm/yarn/pnpm install.", 14.75, ["/Users/you/Projects/site/node_modules", "/Users/you/Projects/old-app/node_modules"]),
  group("user-caches", "App caches", "safe", "Temporary data apps rebuild automatically. Apps may be a little slower the first time.", 6.45, ["/Users/you/Library/Caches/Google", "/Users/you/Library/Caches/com.spotify.client"]),
  group("android-emulators", "Android emulators", "review", "Android virtual devices and their data. Android Studio can recreate them.", 5.31, ["/Users/you/.android/avd/Medium_Phone.avd"]),
  group("npm-cache", "npm cache", "safe", "Downloaded packages. npm fetches them again when needed.", 3.92, ["/Users/you/.npm/_cacache"]),
  group("ios-backups", "iPhone & iPad backups", "careful", "Local device backups. Make sure you have a newer backup before removing.", 2.1, ["/Users/you/Library/Application Support/MobileSync/Backup/00008030-001A"]),
  group("app-web-caches", "App web caches", "safe", "Browser-engine caches inside apps like Slack, Discord, Notion and VS Code. Rebuilt automatically.", 1.83, ["/Users/you/Library/Application Support/Slack/Cache"]),
  group("user-logs", "Logs", "safe", "Diagnostic logs from apps.", 0.05, ["/Users/you/Library/Logs/DiagnosticReports"]),
];

let suggested: CandidateGroup[] = [
  ...candidates,
  group("trash", "Trash", "review", "Items you already deleted. Empty the Trash from Finder when you're sure; that's permanent.", 1.2, ["/Users/you/.Trash"], true),
  group("old-installers", "Installers in Downloads", "review", "Disk images and archives you downloaded more than a week ago. Usually already installed.", 11.1, ["/Users/you/Downloads/ubuntu-24.04-desktop-amd64.iso", "/Users/you/Downloads/Xcode_16.xip", "/Users/you/Downloads/DaVinci_Resolve.dmg"]),
  group("unused-apps", "Apps you haven't used", "review", "Not opened in 3 months. You can reinstall them later.", 3.9, ["/Applications/Blackmagic Proxy Generator Lite.app", "/Applications/Slack.app", "/Applications/Figma.app"]),
  group("stale-large-files", "Large files you haven't opened", "careful", "Files over 100 MB not opened in 6 months. Check before removing; they may be your only copy.", 2.6, ["/Users/you/Documents/wedding-raw.mov", "/Users/you/Movies/old-export.mp4"]),
].sort((a, b) => b.bytes - a.bytes);
let history: CleanupEntry[] = [];

const MB = 1e6;
const dupe = (hash: string, size: number, paths: string[], cloneIdx = -1) => ({
  hash,
  size,
  reclaimable: size * (paths.length - 1 - (cloneIdx >= 0 ? 1 : 0)),
  files: paths.map((path, i) => ({ path, bytes: size, reclaimable: i === cloneIdx ? 0 : size, lastUsed: now - (i + 2) * 20 * day, keep: i === 0 })),
});
const dupeReport = {
  filesCompared: 214,
  bytesRead: 0.61e9,
  groups: [
    dupe("a1b2c3d4e5f60718", 104 * MB, ["/Users/you/Downloads/VSCodeUserSetup-x64-1.90.2.exe", "/Users/you/Downloads/VSCodeUserSetup-x64-1.90.2 (1).exe"]),
    dupe("b1b2c3d4e5f60718", 61 * MB, ["/Users/you/Desktop/System-Design-Alex-Xu-Vol-2.pdf", "/Users/you/Downloads/System-Design-Alex-Xu-Vol-2.pdf", "/Users/you/Documents/Books/System-Design-Alex-Xu-Vol-2 copy.pdf"], 2),
    dupe("c1b2c3d4e5f60718", 21 * MB, ["/Users/you/Downloads/site.zip", "/Users/you/Downloads/site (1).zip"]),
    dupe("d1b2c3d4e5f60718", 8.4 * MB, ["/Users/you/Pictures/birds_2.JPG", "/Users/you/Downloads/birds_2 (1).JPG"]),
  ],
};
(dupeReport as { reclaimable?: number }).reclaimable = dupeReport.groups.reduce((t, g) => t + g.reclaimable, 0);

let mockSettings = { menuBarFreeSpace: true, keepInMenuBar: true, staleDays: 180, onboarded: true, historyDays: 90, notifications: true, notifyNewDevice: true, notifyPermissionGranted: true, notifySensorOn: true };
const app = (name: string, gb: number, kind: string, extra: Partial<Record<string, unknown>> = {}) => ({
  key: `/Applications/${name}.app`, name, bundleId: null, kind, memory: gb * GB, cpu: Math.random() * 8, processes: 1,
  started: now - 5 * 3600, lastActive: now - 600, isActive: false, protected: null, idleHeavy: false, pids: [[1, 1]], ...extra,
});
const memory = {
  system: { total: 17.2 * GB, used: 13.4 * GB, app: 8.5 * GB, wired: 3.6 * GB, compressed: 1.3 * GB, cached: 3.2 * GB, swapUsed: 6.5 * GB, pressure: "warning" },
  trackingSince: now - 3 * 3600,
  apps: [
    app("Google Chrome", 5.3, "app", { processes: 32, lastActive: now - 2 * 3600, idleHeavy: true, cpu: 12.4 }),
    app("Android Studio", 3.76, "background", { processes: 3, lastActive: null, idleHeavy: true }),
    { ...app("macOS system processes", 2.4, "system", { processes: 349 }), key: "system:macOS", protected: "Part of macOS", lastActive: null },
    app("Cursor", 2.24, "app", { processes: 20, isActive: true, cpu: 35.2 }),
    app("Claude", 1.49, "app", { processes: 20, lastActive: now - 300 }),
    app("claude", 0.57, "background", { processes: 2, key: "/Users/you/.local/share/claude/versions/2.1.295", lastActive: null }),
    app("Notion", 0.44, "app", { processes: 7, lastActive: now - 50 * 60 }),
    app("iTerm2", 0.26, "app", { lastActive: now - 30 }),
    app("node", 0.24, "background", { processes: 2, key: "/Users/you/.nvm/versions/node/v22/bin/node", lastActive: null }),
    { ...app("TidySpace", 0.03, "app"), protected: "This is TidySpace" },
  ],
};
const startup = [
  { label: "com.google.keystone.agent", plist: "/Users/you/Library/LaunchAgents/com.google.keystone.agent.plist", program: "/Users/you/Library/Google/GoogleSoftwareUpdate/GoogleSoftwareUpdate.bundle/Contents/Resources/GoogleSoftwareUpdateAgent.app/Contents/MacOS/GoogleSoftwareUpdateAgent", scope: "user", runAtLoad: true, keepAlive: false, disabled: false, running: false },
  { label: "homebrew.mxcl.postgresql@16", plist: "/Users/you/Library/LaunchAgents/homebrew.mxcl.postgresql@16.plist", program: "/usr/local/opt/postgresql@16/bin/postgres", scope: "user", runAtLoad: true, keepAlive: true, disabled: false, running: true },
  { label: "com.wacom.wacomtablet", plist: "/Library/LaunchAgents/com.wacom.wacomtablet.plist", program: "/Library/Application Support/Tablet/WacomTabletDriver.app/Contents/MacOS/WacomTabletDriver", scope: "allUsers", runAtLoad: true, keepAlive: true, disabled: false, running: true },
  { label: "us.zoom.ZoomDaemon", plist: "/Library/LaunchDaemons/us.zoom.ZoomDaemon.plist", program: "/Library/PrivilegedHelperTools/us.zoom.ZoomDaemon", scope: "system", runAtLoad: true, keepAlive: true, disabled: false, running: false },
];

/** Answer like the real backend: after a short, realistic delay. */
const LATENCY_MS = 250;

export function installDevMock() {
  mockIPC(async (cmd, args) => {
    await new Promise((r) => setTimeout(r, LATENCY_MS));
    // Like Tauri's Rust side: integer arguments must be integers.
    for (const [k, v] of Object.entries((args ?? {}) as Record<string, unknown>)) {
      if (typeof v === "number" && ["from", "to", "bucket", "id", "dir"].includes(k) && !Number.isInteger(v)) {
        throw new Error(`invalid args \`${k}\` for command \`${cmd}\`: invalid type: floating point \`${v}\`, expected i64`);
      }
    }
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "volume_info":
        return { total: 250.7 * GB, used: 218.3 * GB, available: 30.2 * GB, purgeable: 2.2 * GB };
      case "latest_scan":
        return summary;
      case "cleanup_candidates":
        return candidates;
      case "memory_snapshot":
        return memory;
      case "launch_items":
        return startup;
      case "quit_app":
        return { signalled: 1, refused: [] };
      case "get_settings":
        return mockSettings;
      case "set_settings":
        mockSettings = a.settings as typeof mockSettings;
        return null;
      case "full_disk_access":
        return false;
      case "take_pending_scan":
        return false;
      case "network_live": {
        const wave = (Math.sin(Date.now() / 3000) + 1.2) * 400_000;
        return {
          down: wave + Math.random() * 200_000,
          up: wave / 6 + Math.random() * 30_000,
          interfaces: ["en0"],
          apps: a.withApps
            ? [
                { key: "/Applications/Google Chrome.app", name: "Google Chrome", system: false, bytesIn: wave * 0.8, bytesOut: wave / 8 },
                { key: "system:nsurlsessiond", name: "Background downloads (nsurlsessiond)", system: true, bytesIn: 40_000, bytesOut: 1_000 },
                { key: "/Applications/Slack.app", name: "Slack", system: false, bytesIn: 3_000, bytesOut: 900 },
              ]
            : null,
        };
      }
      case "network_history": {
        const { from, to, bucket } = a as { from: number; to: number; bucket: number };
        const series = [];
        for (let t = from; t < to; t += bucket) {
          const h = new Date(t * 1000).getHours();
          const busy = bucket === 3600 ? (t > now ? 0 : h >= 9 && h <= 23 ? 1 : 0.1) : 1;
          series.push({ t, bytesIn: Math.round(busy * (bucket === 3600 ? 180e6 : 2.4e9) * (0.4 + Math.random())), bytesOut: Math.round(busy * (bucket === 3600 ? 25e6 : 0.3e9) * (0.4 + Math.random())) });
        }
        const scale = bucket === 3600 ? 1 : 12;
        return {
          series,
          apps: [
            { key: "/Applications/Google Chrome.app", name: "Google Chrome", system: false, bytesIn: 1.9e9 * scale, bytesOut: 210e6 * scale },
            { key: "system:nsurlsessiond", name: "Background downloads (nsurlsessiond)", system: true, bytesIn: 640e6 * scale, bytesOut: 4e6 * scale },
            { key: "/Applications/Slack.app", name: "Slack", system: false, bytesIn: 220e6 * scale, bytesOut: 40e6 * scale },
            { key: "/Applications/zoom.us.app", name: "zoom.us", system: false, bytesIn: 160e6 * scale, bytesOut: 150e6 * scale },
            { key: "system:cloudd", name: "iCloud (cloudd)", system: true, bytesIn: 90e6 * scale, bytesOut: 120e6 * scale },
            { key: "system:mDNSResponder", name: "DNS lookups (mDNSResponder)", system: true, bytesIn: 8e6 * scale, bytesOut: 5e6 * scale },
          ],
        };
      }
      case "network_endpoints": {
        const e = (appKey: string, appName: string, ip: string, host: string | null, provider: string | null, service: string, inMB: number, outMB: number, agoMin: number) => ({
          appKey, appName, system: appKey.startsWith("system:"), ip, port: 443, protocol: "TCP", host, provider, service,
          firstSeen: now - 3 * day, lastSeen: now - agoMin * 60, bytesIn: inMB * 1e6, bytesOut: outMB * 1e6,
        });
        const all = [
          e("/Applications/Notion.app", "Notion", "104.18.22.110", null, null, "HTTPS", 180, 22, 2),
          e("/Applications/Notion.app", "Notion", "3.33.155.12", "a6f5c1d9c2a1b.awsglobalaccelerator.com", null, "HTTPS", 40, 6, 1),
          e("/Applications/Notion.app", "Notion", "13.224.1.2", "server-13-224-1-2.bom50.r.cloudfront.net", "Amazon CloudFront", "HTTPS", 95, 1, 30),
          e("/Applications/Google Chrome.app", "Google Chrome", "142.250.183.14", "bom12s19-in-f14.1e100.net", "Google", "HTTPS (QUIC)", 900, 40, 0),
          e("/Applications/Slack.app", "Slack", "3.120.1.9", "ec2-3-120-1-9.eu-central-1.compute.amazonaws.com", "Amazon Web Services", "HTTPS", 60, 9, 5),
          e("system:apsd", "Push notifications (apsd)", "17.242.13.6", null, null, "Apple push", 0.2, 0.1, 1),
        ];
        const q = String(a.query ?? "").toLowerCase();
        return all.filter((r) => !q || [r.appName, r.host, r.provider, r.ip, r.service].some((f) => f?.toLowerCase().includes(q)));
      }
      case "network_log": {
        const f = a.filter as { from: number; query: string; service: string; openOnly: boolean; appKey: string | null };
        const t = Math.floor(Date.now() / 1000);
        const mk = (id: number, appKey: string, appName: string, ip: string, host: string | null, port: number, protocol: string, service: string, ago: number, len: number | null, inKB: number, outKB: number, pre = false) => ({
          id, appKey, appName, system: appKey.startsWith("system:"), protocol, local: `192.168.1.18:${50000 + id}`, ip, port, host,
          provider: host?.includes("1e100") ? "Google" : host?.includes("cloudfront") ? "Amazon CloudFront" : null, service,
          state: len === null ? "Established" : "Closed", openedAt: t - ago, lastSeen: t, closedAt: len === null ? null : t - ago + len,
          bytesIn: inKB * 1000, bytesOut: outKB * 1000, preexisting: pre,
        });
        const all = [
          mk(9, "/Applications/Notion.app", "Notion", "104.18.22.110", null, 443, "TCP", "HTTPS", 20, null, 48, 6),
          mk(8, "/Applications/Notion.app", "Notion", "3.33.155.12", "a6f5c1.awsglobalaccelerator.com", 443, "TCP", "HTTPS", 95, 12, 210, 18),
          mk(7, "/Applications/Google Chrome.app", "Google Chrome", "142.250.183.14", "bom12s19-in-f14.1e100.net", 443, "UDP", "HTTPS (QUIC)", 140, null, 3200, 120),
          mk(6, "system:mDNSResponder", "DNS lookups (mDNSResponder)", "8.8.8.8", "dns.google", 443, "TCP", "HTTPS", 200, 4, 2, 1),
          mk(5, "/Applications/Slack.app", "Slack", "3.120.1.9", "ec2-3-120-1-9.compute.amazonaws.com", 443, "TCP", "HTTPS", 400, null, 90, 12),
          mk(4, "/Applications/Notion.app", "Notion", "13.224.1.2", "server-13-224-1-2.bom50.r.cloudfront.net", 443, "TCP", "HTTPS", 520, 30, 1900, 3),
          mk(3, "system:apsd", "Push notifications (apsd)", "17.242.13.6", null, 5223, "TCP", "Apple push", 900, null, 4, 2, true),
        ].filter((r) => r.openedAt + (r.closedAt ? r.closedAt - r.openedAt : 0) >= f.from || !r.closedAt);
        const q = (f.query || "").toLowerCase();
        const kind = (s: string) => (s === "HTTPS" ? "https" : s === "HTTPS (QUIC)" ? "quic" : s.startsWith("DNS") ? "dns" : "other");
        return all.filter((r) =>
          (!q || [r.appName, r.host, r.ip, r.service, r.state].some((v) => v?.toLowerCase().includes(q))) &&
          (!f.service || f.service === "all" || kind(r.service) === f.service) &&
          (!f.openOnly || !r.closedAt) && (!f.appKey || r.appKey === f.appKey));
      }
      case "clear_network_log":
        return 0;
      case "network_connections":
        return [
          { protocol: "TCP", local: "192.168.1.18:61588", remote: "142.250.183.14:443", state: "Established", bytesIn: 120000, bytesOut: 9000 },
          { protocol: "UDP", local: "192.168.1.18:51000", remote: "142.250.183.14:443", state: "", bytesIn: 900000, bytesOut: 30000 },
        ];
      case "privacy_overview": {
        const g = (service: string, serviceLabel: string, anchor: string, client: string, appName: string, status: string, daysAgo: number, lastUsed: number | null = null) => ({
          service, serviceLabel, anchor, client, appName, status, changedAt: now - daysAgo * day, canRevoke: !client.startsWith("/"), lastUsed,
        });
        return {
          appPath: "/Applications/TidySpace.app",
          monitoring: true,
          accessError: null,
          fullAccess: true,
          cameraOn: true,
          micOn: true,
          camerasVisible: true,
          inUse: [
            { sensor: "camera", appKey: "/Applications/zoom.us.app", appName: "zoom.us", exact: false },
            { sensor: "microphone", appKey: "/Applications/zoom.us.app", appName: "zoom.us", exact: true },
          ],
          grants: [
            g("kTCCServiceCamera", "Camera", "Privacy_Camera", "us.zoom.xos", "zoom.us", "allowed", 210, now - 30),
            g("kTCCServiceCamera", "Camera", "Privacy_Camera", "com.google.Chrome", "Google Chrome", "allowed", 400, now - 3 * day),
            g("kTCCServiceCamera", "Camera", "Privacy_Camera", "com.tinyspeck.slackmacgap", "Slack", "denied", 90),
            g("kTCCServiceMicrophone", "Microphone", "Privacy_Microphone", "us.zoom.xos", "zoom.us", "allowed", 210, now - 30),
            g("kTCCServiceMicrophone", "Microphone", "Privacy_Microphone", "com.apple.VoiceMemos", "Voice Memos", "allowed", 30, now - 2 * day),
            g("kTCCServiceScreenCapture", "Screen & system audio recording", "Privacy_ScreenCapture", "us.zoom.xos", "zoom.us", "allowed", 200),
            g("kTCCServiceScreenCapture", "Screen & system audio recording", "Privacy_ScreenCapture", "com.obsproject.obs-studio", "OBS", "allowed", 700),
            g("kTCCServiceAccessibility", "Accessibility (control your Mac)", "Privacy_Accessibility", "com.raycast.macos", "Raycast", "allowed", 300),
            g("kTCCServiceSystemPolicyAllFiles", "Full Disk Access", "Privacy_AllFiles", "si.tidyspace.app", "TidySpace", "allowed", 1),
            g("kTCCServiceSystemPolicyAllFiles", "Full Disk Access", "Privacy_AllFiles", "/usr/local/bin/backup", "backup", "allowed", 500),
            g("kTCCServiceSystemPolicyDownloadsFolder", "Downloads folder", "Privacy_FilesAndFolders", "com.google.Chrome", "Google Chrome", "allowed", 380),
          ],
          events: [
            { at: now - 2 * 3600, service: "kTCCServiceScreenCapture", client: "us.zoom.xos", change: "granted", imported: false, serviceLabel: "Screen & system audio recording", appName: "zoom.us" },
            { at: now - 5 * day, service: "kTCCServiceCamera", client: "com.tinyspeck.slackmacgap", change: "revoked", imported: false, serviceLabel: "Camera", appName: "Slack" },
            { at: now - 30 * day, service: "kTCCServiceMicrophone", client: "com.apple.VoiceMemos", change: "granted", imported: true, serviceLabel: "Microphone", appName: "Voice Memos" },
          ],
        };
      }
      case "sensor_history": {
        const sessions = [];
        for (let d = 0; d < 7; d++) {
          for (const [h, len, app, key] of [[10, 45, "zoom.us", "/Applications/zoom.us.app"], [15, 30, "Google Chrome", "/Applications/Google Chrome.app"], [21, 10, "Voice Memos", "/System/Applications/VoiceMemos.app"]] as const) {
            if ((d + h) % 3 === 0) continue;
            const start = new Date(); start.setDate(start.getDate() - d); start.setHours(h, (d * 7) % 50, 0, 0);
            const t = start.getTime() / 1000;
            if (t > now) continue;
            if (app !== "Voice Memos") sessions.push({ sensor: "camera", appKey: key, appName: app, exact: false, startedAt: t, endedAt: t + len * 60 });
            sessions.push({ sensor: "microphone", appKey: key, appName: app, exact: true, startedAt: t, endedAt: t + len * 60 });
          }
        }
        sessions.push({ sensor: "camera", appKey: "/Applications/zoom.us.app", appName: "zoom.us", exact: false, startedAt: now - 1200, endedAt: null });
        return sessions;
      }
      case "revoke_permission":
        return true;
      case "devices_overview": {
        const d = (id: number, kind: string, name: string, details: string, connected: boolean, firstAgoH: number, lastAgoH: number, times: number, builtIn = false, initial = false, vendor: string | null = null) => ({
          id, kind, key: `${kind}:${id}`, name, vendor, details, builtIn, firstSeen: now - firstAgoH * 3600, lastSeen: now - lastAgoH * 3600, timesConnected: times, connected, initial,
        });
        const devices = [
          d(1, "usb", "SanDisk Ultra", "USB 3 (5 Gb/s)", true, 2, 0, 1, false, false, "SanDisk"),
          d(2, "storage", "SANDISK", "exFAT, 64 GB", true, 2, 0, 1),
          d(3, "bluetooth", "boAt Airdopes 311V2", "Headphones · battery 70%", true, 400, 0, 23),
          d(4, "display", "External display", "2560 × 1440", false, 300, 20, 14),
          d(5, "power", "Power adapter (87 W)", "Charging", true, 800, 0, 40, false, true),
          d(6, "network", "iPhone USB", "en7", false, 30, 6, 2),
          d(7, "usb", "Apple T2 Controller", "USB 2 (480 Mb/s)", true, 900, 0, 1, true, true, "Apple Inc."),
        ];
        const ev = (id: number, deviceId: number, agoH: number, event: string) => {
          const dv = devices.find((x) => x.id === deviceId)!;
          return { id, deviceId, at: now - agoH * 3600, event, kind: dv.kind, name: dv.name, builtIn: dv.builtIn };
        };
        return {
          devices,
          events: [
            ev(1, 1, 2, "attached"), ev(2, 2, 2, "attached"), ev(3, 3, 9, "attached"),
            ev(4, 4, 22, "attached"), ev(5, 4, 20, "detached"), ev(6, 6, 10, "attached"), ev(7, 6, 6, "detached"),
            ev(8, 5, 30, "present"), ev(9, 7, 30, "present"),
          ],
        };
      }
      case "camera_hardware":
        return "FaceTime HD Camera (Built-in)";
      case "restart_camera_service":
        return null;
      case "clear_history":
      case "test_notification":
        return null;
      case "hardware_report":
        return {
          battery: { cycleCount: 886, designCycles: 1000, maxCapacityMah: 5192, designCapacityMah: 7336, healthPercent: 70.8, condition: "Check Battery", chargePercent: 76, temperatureC: 31.1, isCharging: false, onPower: false, adapterWatts: null, permanentFailure: false },
          disk: { model: "APPLE SSD AP0256M", solidState: true, smartStatus: "Verified" },
          displays: [{ id: 1, builtIn: true, main: true, widthPx: 3360, heightPx: 2100, refreshHz: 60, maxRefreshHz: 60 }],
        };
      case "suggestions":
        return suggested;
      case "find_duplicates": {
        const send = (a.onEvent as { onmessage: (e: unknown) => void }).onmessage;
        let done = 0;
        const t = setInterval(() => {
          done += 30;
          send({ kind: "progress", stage: done < 100 ? 1 : 2, done: done % 100, total: 100, bytesRead: done * 3e6 });
          if (done >= 210) {
            clearInterval(t);
            send({ kind: "done", report: dupeReport });
          }
        }, 250);
        return null;
      }
      case "replace_with_clones": {
        const extras = a.extras as string[];
        return { replaced: extras.map((p) => ({ path: p, bytes: 20 * MB })), failed: [], bytes: extras.length * 20 * MB };
      }
      case "cleanup_history":
        return history;
      case "move_to_trash": {
        const paths = new Set(a.paths as string[]);
        const items = suggested.flatMap((g) => g.items).filter((i) => paths.has(i.path));
        suggested = suggested
          .map((g) => {
            const left = g.items.filter((i) => !paths.has(i.path));
            return { ...g, items: left, itemCount: left.length, bytes: left.reduce((t, i) => t + i.bytes, 0) };
          })
          .filter((g) => g.itemCount > 0);
        const known = new Map(items.map((i) => [i.path, i.bytes]));
        const moved = [...paths].map((p) => ({ path: p, bytes: known.get(p) ?? 50 * MB }));
        const bytes = moved.reduce((t, m) => t + m.bytes, 0);
        const id = history.length + 1;
        history = [{ id, createdAt: now, undoneAt: null, bytes, items: moved.length, inTrash: moved.length }, ...history];
        return { cleanupId: id, bytes, moved, failed: [] };
      }
      case "undo_cleanup": {
        const h = history.find((x) => x.id === a.id)!;
        const n = h.inTrash;
        history = history.map((x) => (x.id === a.id ? { ...x, inTrash: 0, undoneAt: now } : x));
        return { restored: Array.from({ length: n }, (_, i) => ({ path: `item-${i}`, bytes: 0 })), failed: [] };
      }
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
