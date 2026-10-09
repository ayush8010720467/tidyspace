export type CheckId = "battery" | "disk" | "pixels" | "refresh" | "camera" | "microphone" | "speakers" | "pointer";
export type Outcome = "pass" | "issue";

export interface Result {
  outcome: Outcome;
  note: string;
}

export const CHECKS: { id: CheckId; label: string }[] = [
  { id: "battery", label: "Battery" },
  { id: "disk", label: "Startup disk" },
  { id: "pixels", label: "Screen pixels" },
  { id: "refresh", label: "Refresh rate" },
  { id: "camera", label: "Camera" },
  { id: "microphone", label: "Microphone" },
  { id: "speakers", label: "Speakers" },
  { id: "pointer", label: "Mouse & trackpad" },
];

/** Results of this session's hardware checks. */
class HwStore {
  results = $state<Partial<Record<CheckId, Result>>>({});

  set(id: CheckId, outcome: Outcome, note: string) {
    this.results = { ...this.results, [id]: { outcome, note } };
  }
}

export const hw = new HwStore();
