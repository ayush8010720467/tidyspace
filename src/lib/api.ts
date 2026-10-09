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
}

export interface Candidate {
  dirId: number;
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

export type ScanEvent =
  | { kind: "progress"; files: number; dirs: number; bytes: number; current: string }
  | { kind: "done"; summary: ScanSummary | null }
  | { kind: "cancelled" }
  | { kind: "failed"; message: string };

export const volumeInfo = () => invoke<VolumeInfo>("volume_info");
export const latestScan = () => invoke<ScanSummary | null>("latest_scan");
export const dirChildren = (dir: number | null) => invoke<DirListing>("dir_children", { dir });
export const cleanupCandidates = () => invoke<CandidateGroup[]>("cleanup_candidates");
export const cancelScan = () => invoke<void>("cancel_scan");
export const revealInFinder = (path: string) => invoke<void>("reveal_in_finder", { path });
export const openFullDiskAccess = () => invoke<void>("open_full_disk_access");

export function startScan(onEvent: (e: ScanEvent) => void): Promise<void> {
  const channel = new Channel<ScanEvent>();
  channel.onmessage = onEvent;
  return invoke("start_scan", { onEvent: channel });
}
