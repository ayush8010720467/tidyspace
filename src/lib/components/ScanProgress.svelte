<script lang="ts">
  import { scan } from "$lib/scan.svelte";
  import { formatBytes, formatCount } from "$lib/format";

  // Keep the end of the path, which is the informative part.
  const tail = (s: string, n: number) => (s.length > n ? "…" + s.slice(-n) : s);
</script>

{#if scan.progress}
  <div class="card" aria-live="polite">
    <div class="line"><span class="sweep"></span></div>
    <div class="stats">
      <span><strong>{formatBytes(scan.progress.bytes)}</strong> found</span>
      <span>{formatCount(scan.progress.files)} files</span>
      <span>{formatCount(scan.progress.dirs)} folders</span>
    </div>
    <div class="current" title={scan.progress.current}>{tail(scan.progress.current, 90)}</div>
  </div>
{/if}

<style>
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 14px 16px;
    display: grid;
    gap: 8px;
  }
  /* Indeterminate: we don't know the file count up front, so no fake percentage. */
  .line {
    height: 3px;
    background: var(--gridline);
    border-radius: 2px;
    overflow: hidden;
  }
  .sweep {
    display: block;
    width: 30%;
    height: 100%;
    background: var(--accent);
    border-radius: 2px;
    animation: sweep 1.4s ease-in-out infinite;
  }
  @keyframes sweep {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(340%);
    }
  }
  .stats {
    display: flex;
    gap: 20px;
    color: var(--text-secondary);
    font-size: 13px;
    font-variant-numeric: tabular-nums;
  }
  .stats strong {
    color: var(--text-primary);
  }
  .current {
    color: var(--text-muted);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
