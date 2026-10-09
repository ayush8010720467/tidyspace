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
