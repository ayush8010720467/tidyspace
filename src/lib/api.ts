import { invoke } from "@tauri-apps/api/core";

export interface VolumeInfo {
  total: number;
  available: number;
  used: number;
}

export const volumeInfo = () => invoke<VolumeInfo>("volume_info");
