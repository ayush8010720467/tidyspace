const UNITS = ["B", "KB", "MB", "GB", "TB"];

/** Decimal units (1 GB = 10^9 bytes), matching Finder. */
export function formatBytes(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < UNITS.length - 1) {
    value /= 1000;
    unit++;
  }
  const digits = unit >= 3 ? (value < 10 ? 2 : 1) : 0;
  return `${value.toFixed(digits)} ${UNITS[unit]}`;
}

export function formatCount(n: number): string {
  return new Intl.NumberFormat(undefined, { notation: n >= 100_000 ? "compact" : "standard" }).format(n);
}

/** "3 days ago", "2 months ago" from seconds since the epoch. */
export function formatAgo(epochSecs: number, now = Date.now() / 1000): string {
  const rtf = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
  const d = epochSecs - now;
  const abs = Math.abs(d);
  if (abs < 3600) return rtf.format(Math.round(d / 60), "minute");
  if (abs < 86400) return rtf.format(Math.round(d / 3600), "hour");
  if (abs < 86400 * 45) return rtf.format(Math.round(d / 86400), "day");
  if (abs < 86400 * 365) return rtf.format(Math.round(d / (86400 * 30)), "month");
  return rtf.format(Math.round(d / (86400 * 365)), "year");
}

/** "1.2 MB/s" */
export const formatRate = (bytesPerSec: number) => `${formatBytes(Math.max(0, Math.round(bytesPerSec)))}/s`;
