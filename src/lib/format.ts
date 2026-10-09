const UNITS = ["B", "KB", "MB", "GB", "TB"];

/** Decimal units (1 GB = 10^9 bytes), matching Finder. */
export function formatBytes(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < UNITS.length - 1) {
    value /= 1000;
    unit++;
  }
  return `${value.toFixed(unit >= 3 ? 1 : 0)} ${UNITS[unit]}`;
}
