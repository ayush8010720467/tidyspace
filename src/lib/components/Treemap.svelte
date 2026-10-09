<script lang="ts">
  import { onMount } from "svelte";
  import Tooltip from "./Tooltip.svelte";
  import type { TreeNode } from "$lib/api";
  import { categoryInfo, displayName, kindCategoryLabel, resolveColor } from "$lib/categories";
  import { formatAgo, formatBytes, formatCount } from "$lib/format";
  import { luminance, squarify, type Rect } from "$lib/treemap";

  let {
    nodes,
    total,
    dimmed = false,
    onopen,
  }: { nodes: TreeNode[]; total: number; dimmed?: boolean; onopen: (n: TreeNode) => void } = $props();

  let container = $state<HTMLDivElement>();
  let canvas = $state<HTMLCanvasElement>();
  let size = $state({ w: 0, h: 0 });
  let themeTick = $state(0);
  let hover = $state<{ node: TreeNode; x: number; y: number } | null>(null);

  const GAP = 2; // surface gap between cells
  const RADIUS = 4;

  let rects = $derived(squarify(nodes, (n) => n.bytes, { x: 0, y: 0, w: size.w, h: size.h }));

  function fillFor(n: TreeNode): string {
    // Aggregates ("smaller files", "more items") are context, not entities: neutral gray.
    if (n.kind === "smallFiles" || n.kind === "rest") return resolveColor("var(--neutral-other)");
    return resolveColor(categoryInfo(n.category).color);
  }

  function ellipsize(ctx: CanvasRenderingContext2D, text: string, max: number): string | null {
    if (ctx.measureText(text).width <= max) return text;
    let lo = 0;
    let hi = text.length;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (ctx.measureText(text.slice(0, mid) + "…").width <= max) lo = mid;
      else hi = mid - 1;
    }
    return lo >= 3 ? text.slice(0, lo) + "…" : null;
  }

  function draw() {
    void themeTick;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(size.w * dpr);
    canvas.height = Math.round(size.h * dpr);
    const ctx = canvas.getContext("2d")!;
    ctx.scale(dpr, dpr);
    ctx.clearRect(0, 0, size.w, size.h);
    const ink = resolveColor("var(--text-primary-on-light)");
    const inkLight = "#ffffff";

    for (const r of rects) {
      const x = r.x + GAP / 2;
      const y = r.y + GAP / 2;
      const w = r.w - GAP;
      const h = r.h - GAP;
      if (w <= 0 || h <= 0) continue;
      const fill = fillFor(r.item);
      ctx.fillStyle = fill;
      ctx.beginPath();
      ctx.roundRect(x, y, w, h, Math.min(RADIUS, w / 2, h / 2));
      ctx.fill();
      if (hover?.node === r.item) {
        ctx.fillStyle = "rgba(255,255,255,0.18)";
        ctx.fill();
      }

      // Label only when name + size fit with padding; otherwise the tooltip and table carry it.
      if (w < 56 || h < 34) continue;
      // Whichever ink contrasts more with this fill (WCAG ratio).
      const l = luminance(fill);
      ctx.fillStyle = (l + 0.05) / (luminance(ink) + 0.05) > 1.05 / (l + 0.05) ? ink : inkLight;
      ctx.font = "600 12px system-ui, -apple-system, sans-serif";
      const name = ellipsize(ctx, displayName(r.item.name), w - 16);
      if (!name) continue;
      ctx.fillText(name, x + 8, y + 18);
      ctx.font = "12px system-ui, -apple-system, sans-serif";
      ctx.globalAlpha = 0.85;
      ctx.fillText(formatBytes(r.item.bytes), x + 8, y + 33);
      ctx.globalAlpha = 1;
    }
  }

  $effect(draw);

  function hitTest(e: MouseEvent): (Rect & { item: TreeNode }) | undefined {
    const box = canvas!.getBoundingClientRect();
    const px = e.clientX - box.left;
    const py = e.clientY - box.top;
    // Hit area includes the gap, so the pointer never falls "between" cells.
    return rects.find((r) => px >= r.x && px < r.x + r.w && py >= r.y && py < r.y + r.h);
  }

  onMount(() => {
    const ro = new ResizeObserver(([entry]) => {
      size = { w: entry.contentRect.width, h: entry.contentRect.height };
    });
    ro.observe(container!);
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onTheme = () => themeTick++;
    mq.addEventListener("change", onTheme);
    return () => {
      ro.disconnect();
      mq.removeEventListener("change", onTheme);
    };
  });
</script>

<div class="treemap" class:dimmed bind:this={container}>
  <canvas
    bind:this={canvas}
    style:width="{size.w}px"
    style:height="{size.h}px"
    class:clickable={hover?.node.kind === "dir"}
    onpointermove={(e) => {
      const r = hitTest(e);
      hover = r ? { node: r.item, x: e.clientX, y: e.clientY } : null;
    }}
    onpointerleave={() => (hover = null)}
    onclick={(e) => {
      const r = hitTest(e);
      if (r?.item.kind === "dir") onopen(r.item);
    }}
    aria-label="Storage map. The table below lists the same items."
  ></canvas>
</div>

{#if hover}
  {@const n = hover.node}
  <Tooltip x={hover.x} y={hover.y}>
    <strong>{formatBytes(n.bytes)}</strong>
    <span> · {((n.bytes / total) * 100).toFixed(1)}%</span>
    <div>{displayName(n.name)}</div>
    <div>
      <span class="key" style:background={fillFor(n)}></span>{n.kind === "smallFiles" || n.kind === "rest"
        ? "Grouped"
        : kindCategoryLabel(n.category, n.kind === "dir")}
    </div>
    {#if n.kind === "dir"}<div>{formatCount(n.files)} files · click to open</div>{/if}
    {#if n.lastUsed && n.kind === "file"}<div>Last used {formatAgo(n.lastUsed)}</div>{/if}
  </Tooltip>
{/if}

<style>
  .treemap {
    position: relative;
    width: 100%;
    height: 100%;
    min-height: 240px;
    background: var(--surface-1);
    transition: opacity 0.15s;
  }
  .dimmed {
    opacity: 0.55;
  }
  canvas {
    display: block;
    position: absolute;
    inset: 0;
  }
  .clickable {
    cursor: pointer;
  }
</style>
