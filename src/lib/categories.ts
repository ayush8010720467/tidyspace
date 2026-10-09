import type { Category } from "./api";

/**
 * Fixed category → color-slot mapping. The order matches the Rust `Category` enum and
 * the validated categorical palette order; a category keeps its color everywhere.
 * "Other" is deliberately neutral gray, not a ninth hue.
 */
export const CATEGORIES: { key: Category; label: string; color: string }[] = [
  { key: "apps", label: "Apps", color: "var(--series-1)" },
  { key: "appData", label: "App data, Mail & backups", color: "var(--series-2)" },
  { key: "documents", label: "Documents & Desktop", color: "var(--series-3)" },
  { key: "downloads", label: "Downloads", color: "var(--series-4)" },
  { key: "media", label: "Photos, Music & Movies", color: "var(--series-5)" },
  { key: "developer", label: "Developer & projects", color: "var(--series-6)" },
  { key: "caches", label: "Caches & logs", color: "var(--series-7)" },
  { key: "trash", label: "Trash", color: "var(--series-8)" },
  { key: "other", label: "Other files", color: "var(--neutral-other)" },
];

export const categoryInfo = (key: Category) => CATEGORIES.find((c) => c.key === key) ?? CATEGORIES[8];

/** Resolves a `var(--x)` color against the document, for canvas drawing. */
export function resolveColor(color: string, el: Element = document.documentElement): string {
  const m = /^var\((--[\w-]+)\)$/.exec(color);
  return m ? getComputedStyle(el).getPropertyValue(m[1]).trim() : color;
}

/** Human name for a scan root: the home folder reads as "Home". */
export const displayName = (name: string) => name.replace(/^\/Users\/[^/]+$/, "Home");

/** Tooltip/table label: an uncategorized folder usually holds a mix of things. */
export const kindCategoryLabel = (key: Category, isDir: boolean) =>
  key === "other" && isDir ? "Mixed contents" : categoryInfo(key).label;
