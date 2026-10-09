<script lang="ts">
  import { onMount } from "svelte";
  import { volumeInfo, type VolumeInfo } from "$lib/api";
  import { formatBytes } from "$lib/format";

  let volume = $state<VolumeInfo | null>(null);
  let error = $state<string | null>(null);

  const RADIUS = 70;
  const CIRCUMFERENCE = 2 * Math.PI * RADIUS;
  let usedFraction = $derived(volume ? volume.used / volume.total : 0);

  onMount(async () => {
    try {
      volume = await volumeInfo();
    } catch (e) {
      error = String(e);
    }
  });
</script>

<main>
  <h1>Storage</h1>

  {#if error}
    <p class="error">Couldn't read disk info: {error}</p>
  {:else if volume}
    <section class="overview">
      <svg viewBox="0 0 180 180" class="ring" role="img" aria-label="{Math.round(usedFraction * 100)}% used">
        <circle cx="90" cy="90" r={RADIUS} class="track" />
        <circle
          cx="90"
          cy="90"
          r={RADIUS}
          class="used"
          stroke-dasharray={CIRCUMFERENCE}
          stroke-dashoffset={CIRCUMFERENCE * (1 - usedFraction)}
        />
        <text x="90" y="86" class="big">{formatBytes(volume.available)}</text>
        <text x="90" y="108" class="small">available</text>
      </svg>

      <dl>
        <div><dt>Used</dt><dd>{formatBytes(volume.used)}</dd></div>
        <div><dt>Available</dt><dd>{formatBytes(volume.available)}</dd></div>
        <div><dt>Total</dt><dd>{formatBytes(volume.total)}</dd></div>
      </dl>
    </section>
  {:else}
    <p class="muted">Reading disk…</p>
  {/if}
</main>

<style>
  :root {
    --bg: #f7f7f8;
    --fg: #16161a;
    --muted: #6b6b76;
    --track: #e3e3e8;
    --accent: #3b6cf6;
    --danger: #c0392b;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif;
    color: var(--fg);
    background: var(--bg);
    -webkit-font-smoothing: antialiased;
  }
  @media (prefers-color-scheme: dark) {
    :root {
      --bg: #1c1c1f;
      --fg: #ececf1;
      --muted: #9a9aa6;
      --track: #34343a;
      --accent: #6b8fff;
      --danger: #ff6b5b;
    }
  }
  :global(body) {
    margin: 0;
    background: var(--bg);
  }
  main {
    padding: 32px 40px;
  }
  h1 {
    font-size: 22px;
    font-weight: 600;
    margin: 0 0 24px;
  }
  .overview {
    display: flex;
    align-items: center;
    gap: 48px;
  }
  .ring {
    width: 200px;
    height: 200px;
  }
  .ring circle {
    fill: none;
    stroke-width: 16;
  }
  .track {
    stroke: var(--track);
  }
  .used {
    stroke: var(--accent);
    stroke-linecap: round;
    transform: rotate(-90deg);
    transform-origin: 50% 50%;
    transition: stroke-dashoffset 0.6s ease;
  }
  .big {
    font-size: 20px;
    font-weight: 600;
    text-anchor: middle;
    fill: var(--fg);
  }
  .small {
    font-size: 12px;
    text-anchor: middle;
    fill: var(--muted);
  }
  dl {
    margin: 0;
    display: grid;
    gap: 12px;
  }
  dl div {
    display: flex;
    gap: 16px;
    justify-content: space-between;
    min-width: 200px;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    font-variant-numeric: tabular-nums;
    font-weight: 500;
  }
  .muted {
    color: var(--muted);
  }
  .error {
    color: var(--danger);
  }
</style>
