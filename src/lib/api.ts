import { Channel, invoke } from "@tauri-apps/api/core";

export interface VolumeInfo {
  total: number;
  available: number;
  used: number;
  purgeable: number;
}

export type Category =
  | "apps"
  | "appData"
  | "documents"
  | "downloads"
  | "media"
  | "developer"
  | "caches"
  | "trash"
  | "other";

export interface CategoryTotal {
  category: Category;
  bytes: number;
  files: number;
}

export interface ScanSummary {
  id: number;
  startedAt: number;
  finishedAt: number;
  totalBytes: number;
  files: number;
  dirs: number;
  denied: number;
  categories: CategoryTotal[];
}

export type NodeKind = "dir" | "file" | "smallFiles" | "rest";

export interface TreeNode {
  kind: NodeKind;
  id: number | null;
  name: string;
  bytes: number;
  files: number;
  category: Category;
  lastUsed: number | null;
}

export interface Crumb {
  id: number;
  name: string;
}

export interface DirListing {
  path: Crumb[];
  fullPath: string | null;
  bytes: number;
  children: TreeNode[];
}

export type Risk = "safe" | "review" | "careful";

export interface CleanupRule {
  id: string;
  name: string;
  why: string;
  risk: Risk;
  /** Shown for information; the user acts on it in Finder (e.g. the Trash). */
  manual: boolean;
}

export interface Candidate {
  id: number;
  isDir: boolean;
  path: string;
  bytes: number;
  files: number;
  lastUsed: number;
}

export interface CandidateGroup {
  rule: CleanupRule;
  bytes: number;
  items: Candidate[];
  itemCount: number;
}

export interface Moved {
  path: string;
  bytes: number;
}

export interface Failed {
  path: string;
  reason: string;
}

export interface CleanupReport {
  cleanupId: number | null;
  bytes: number;
  moved: Moved[];
  failed: Failed[];
}

export interface CleanupEntry {
  id: number;
  createdAt: number;
  undoneAt: number | null;
  bytes: number;
  items: number;
  inTrash: number;
}

export interface UndoReport {
  restored: Moved[];
  failed: Failed[];
}

export interface DupeFile {
  path: string;
  bytes: number;
  /** What removing this copy actually frees (0 for an APFS clone). */
  reclaimable: number;
  lastUsed: number;
  keep: boolean;
}

export interface DupeGroup {
  size: number;
  hash: string;
  files: DupeFile[];
  reclaimable: number;
}

export interface DupeReport {
  groups: DupeGroup[];
  reclaimable: number;
  filesCompared: number;
  bytesRead: number;
}

export interface CloneReport {
  replaced: Moved[];
  failed: Failed[];
  bytes: number;
}

export type DupeEvent =
  | { kind: "progress"; stage: number; done: number; total: number; bytesRead: number }
  | { kind: "done"; report: DupeReport }
  | { kind: "cancelled" }
  | { kind: "failed"; message: string };

export type Pressure = "normal" | "warning" | "critical";

export interface SystemMemory {
  total: number;
  used: number;
  app: number;
  wired: number;
  compressed: number;
  cached: number;
  swapUsed: number;
  pressure: Pressure;
}

export type AppKind = "app" | "menuBar" | "background" | "system";

export interface AppUsage {
  key: string;
  name: string;
  bundleId: string | null;
  kind: AppKind;
  memory: number;
  cpu: number;
  processes: number;
  started: number;
  lastActive: number | null;
  isActive: boolean;
  protected: string | null;
  idleHeavy: boolean;
  pids: [number, number][];
}

export interface MemorySnapshot {
  system: SystemMemory;
  apps: AppUsage[];
  trackingSince: number;
}

export interface QuitResult {
  signalled: number;
  refused: string[];
}

export interface LaunchItem {
  label: string;
  plist: string;
  program: string | null;
  scope: "user" | "allUsers" | "system";
  runAtLoad: boolean;
  keepAlive: boolean;
  disabled: boolean;
  running: boolean;
}

export interface Settings {
  menuBarFreeSpace: boolean;
  keepInMenuBar: boolean;
  staleDays: number;
  onboarded: boolean;
  historyDays: number;
  notifications: boolean;
  notifyNewDevice: boolean;
  notifyPermissionGranted: boolean;
  notifySensorOn: boolean;
}

export interface Battery {
  cycleCount: number;
  designCycles: number | null;
  maxCapacityMah: number;
  designCapacityMah: number;
  healthPercent: number;
  condition: string | null;
  chargePercent: number | null;
  temperatureC: number | null;
  isCharging: boolean;
  onPower: boolean;
  adapterWatts: number | null;
  permanentFailure: boolean;
}

export interface Disk {
  model: string;
  solidState: boolean;
  smartStatus: string;
}

export interface Display {
  id: number;
  builtIn: boolean;
  main: boolean;
  widthPx: number;
  heightPx: number;
  refreshHz: number;
  maxRefreshHz: number;
}

export interface HardwareReport {
  battery: Battery | null;
  disk: Disk | null;
  displays: Display[];
}

export interface AppTraffic {
  key: string;
  name: string;
  system: boolean;
  bytesIn: number;
  bytesOut: number;
}

export interface NetworkLive {
  down: number;
  up: number;
  interfaces: string[];
  apps: AppTraffic[] | null;
}

export interface TrafficPoint {
  t: number;
  bytesIn: number;
  bytesOut: number;
}

export interface NetworkHistory {
  series: TrafficPoint[];
  apps: AppTraffic[];
}

export interface Connection {
  protocol: string;
  local: string;
  remote: string;
  state: string;
  bytesIn: number;
  bytesOut: number;
}

export type Sensor = "camera" | "microphone";

export interface SensorUse {
  sensor: Sensor;
  appKey: string;
  appName: string;
  exact: boolean;
}

export interface SensorSession extends SensorUse {
  startedAt: number;
  endedAt: number | null;
}

export interface GrantRow {
  service: string;
  serviceLabel: string;
  anchor: string;
  client: string;
  appName: string;
  status: "allowed" | "denied" | "limited" | "unknown";
  changedAt: number;
  canRevoke: boolean;
  lastUsed: number | null;
}

export interface EventRow {
  at: number;
  service: string;
  client: string;
  change: "granted" | "revoked" | "denied" | "limited";
  imported: boolean;
  serviceLabel: string;
  appName: string;
}

export interface PrivacyOverview {
  fullAccess: boolean;
  grants: GrantRow[];
  events: EventRow[];
  cameraOn: boolean;
  micOn: boolean;
  camerasVisible: boolean;
  inUse: SensorUse[];
  appPath: string;
  monitoring: boolean;
  accessError: string | null;
}

export interface EndpointRow {
  appKey: string;
  appName: string;
  system: boolean;
  ip: string;
  port: number;
  protocol: string;
  host: string | null;
  provider: string | null;
  service: string;
  firstSeen: number;
  lastSeen: number;
  bytesIn: number;
  bytesOut: number;
}

export interface LogRow {
  id: number;
  appKey: string;
  appName: string;
  system: boolean;
  protocol: string;
  local: string;
  ip: string;
  port: number;
  host: string | null;
  provider: string | null;
  service: string;
  state: string;
  openedAt: number;
  lastSeen: number;
  closedAt: number | null;
  bytesIn: number;
  bytesOut: number;
  preexisting: boolean;
}

export interface LogFilter {
  from: number;
  to: number;
  query: string;
  appKey: string | null;
  service: string | null;
  openOnly: boolean;
  limit: number;
}

export type DeviceKind = "usb" | "bluetooth" | "display" | "storage" | "audio" | "network" | "power";

export interface DeviceRow {
  id: number;
  kind: DeviceKind;
  key: string;
  name: string;
  vendor: string | null;
  details: string;
  builtIn: boolean;
  firstSeen: number;
  lastSeen: number;
  timesConnected: number;
  connected: boolean;
  initial: boolean;
}

export interface DeviceEvent {
  id: number;
  deviceId: number;
  at: number;
  event: "attached" | "detached" | "present";
  kind: DeviceKind;
  name: string;
  builtIn: boolean;
}

export type ScanEvent =
  | { kind: "progress"; files: number; dirs: number; bytes: number; current: string }
  | { kind: "done"; summary: ScanSummary | null }
  | { kind: "cancelled" }
  | { kind: "failed"; message: string };

export const volumeInfo = () => invoke<VolumeInfo>("volume_info");
export const latestScan = () => invoke<ScanSummary | null>("latest_scan");
export const dirChildren = (dir: number | null) => invoke<DirListing>("dir_children", { dir });
export const cleanupCandidates = () => invoke<CandidateGroup[]>("cleanup_candidates");
export const suggestions = (staleDays: number) => invoke<CandidateGroup[]>("suggestions", { staleDays });
export const moveToTrash = (paths: string[]) => invoke<CleanupReport>("move_to_trash", { paths });
export const cleanupHistory = () => invoke<CleanupEntry[]>("cleanup_history");
export const undoCleanup = (id: number) => invoke<UndoReport>("undo_cleanup", { id });
export const openTrash = () => invoke<void>("open_trash");
export const cancelScan = () => invoke<void>("cancel_scan");
export const revealInFinder = (path: string) => invoke<void>("reveal_in_finder", { path });
export const openFullDiskAccess = () => invoke<void>("open_full_disk_access");

export const memorySnapshot = () => invoke<MemorySnapshot>("memory_snapshot");
export const quitApp = (pids: [number, number][], force: boolean) => invoke<QuitResult>("quit_app", { pids, force });
export const launchItems = () => invoke<LaunchItem[]>("launch_items");
export const openLoginItems = () => invoke<void>("open_login_items");
export const getSettings = () => invoke<Settings>("get_settings");
export const setSettings = (settings: Settings) => invoke<void>("set_settings", { settings });
export const fullDiskAccess = () => invoke<boolean>("full_disk_access");
export const takePendingScan = () => invoke<boolean>("take_pending_scan");
export const hardwareReport = () => invoke<HardwareReport>("hardware_report");
export const openPrivacySettings = (pane: string) => invoke<void>("open_privacy_settings", { pane });
export const privacyOverview = () => invoke<PrivacyOverview>("privacy_overview");
/** The backend takes whole seconds; JS time math produces fractions. */
const secs = (t: number) => Math.floor(t);

export const sensorHistory = (from: number, to: number) =>
  invoke<SensorSession[]>("sensor_history", { from: secs(from), to: secs(to) });
export const revokePermission = (service: string, client: string) => invoke<boolean>("revoke_permission", { service, client });
export const networkLive = (withApps: boolean) => invoke<NetworkLive>("network_live", { withApps });
export const networkHistory = (from: number, to: number, bucket: number) =>
  invoke<NetworkHistory>("network_history", { from: secs(from), to: secs(to), bucket: secs(bucket) });
export const networkEndpoints = (from: number, to: number, query: string) =>
  invoke<EndpointRow[]>("network_endpoints", { from: secs(from), to: secs(to), query });
export const networkLog = (f: LogFilter) =>
  invoke<LogRow[]>("network_log", { filter: { ...f, from: secs(f.from), to: secs(f.to) } });
export const clearNetworkLog = () => invoke<number>("clear_network_log");
export const networkConnections = (appKey: string) => invoke<Connection[]>("network_connections", { appKey });
export const devicesOverview = (from: number, to: number) =>
  invoke<{ devices: DeviceRow[]; events: DeviceEvent[] }>("devices_overview", { from: secs(from), to: secs(to) });
export const clearHistory = () => invoke<void>("clear_history");
export const testNotification = () => invoke<void>("test_notification");
export const cameraHardware = () => invoke<string | null>("camera_hardware");
export const restartCameraService = () => invoke<void>("restart_camera_service");
export const cancelDuplicates = () => invoke<void>("cancel_duplicates");
export const replaceWithClones = (keep: string, extras: string[]) =>
  invoke<CloneReport>("replace_with_clones", { keep, extras });

export function findDuplicates(onEvent: (e: DupeEvent) => void): Promise<void> {
  const channel = new Channel<DupeEvent>();
  channel.onmessage = onEvent;
  return invoke("find_duplicates", { onEvent: channel });
}

export function startScan(onEvent: (e: ScanEvent) => void): Promise<void> {
  const channel = new Channel<ScanEvent>();
  channel.onmessage = onEvent;
  return invoke("start_scan", { onEvent: channel });
}
