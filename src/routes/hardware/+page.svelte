<script lang="ts">
  import { onMount } from "svelte";
  import { hardwareReport, type HardwareReport } from "$lib/api";
  import { CHECKS, hw } from "$lib/hw.svelte";
  import BatteryCheck from "$lib/components/hw/BatteryCheck.svelte";
  import CameraCheck from "$lib/components/hw/CameraCheck.svelte";
  import DiskCheck from "$lib/components/hw/DiskCheck.svelte";
  import MicCheck from "$lib/components/hw/MicCheck.svelte";
  import PixelCheck from "$lib/components/hw/PixelCheck.svelte";
  import PointerCheck from "$lib/components/hw/PointerCheck.svelte";
  import RefreshCheck from "$lib/components/hw/RefreshCheck.svelte";
  import SpeakerCheck from "$lib/components/hw/SpeakerCheck.svelte";
  import Skeleton from "$lib/components/Skeleton.svelte";

  let report = $state<HardwareReport | null>(null);
  let error = $state<string | null>(null);

  onMount(async () => {
    try {
      report = await hardwareReport();
    } catch (e) {
      error = String(e);
    }
  });

  // A desktop Mac has no battery: leave that check out rather than "not checked".
  let checks = $derived(CHECKS.filter((c) => c.id !== "battery" || report?.battery));
  let passed = $derived(checks.filter((c) => hw.results[c.id]?.outcome === "pass").length);
  let issues = $derived(checks.filter((c) => hw.results[c.id]?.outcome === "issue"));
  let main = $derived(report?.displays.find((d) => d.main) ?? report?.displays[0]);
</script>

<div class="page">
  <header>
    <h1>Hardware check</h1>
    <p class="sub">Quick tests to confirm your Mac's parts work. Battery and disk are read automatically; the rest take a few seconds each.</p>
  </header>

  <section class="summary" aria-live="polite">
    <div class="counts">
      <span><strong>{passed}</strong> working</span>
      <span><strong>{issues.length}</strong> to check</span>
      <span><strong>{checks.length - passed - issues.length}</strong> not run yet</span>
    </div>
    <div class="pills">
      {#each checks as c (c.id)}
        {@const r = hw.results[c.id]}
        <a class="pill {r?.outcome ?? 'idle'}" href="#check-{c.id}">
          <span class="dot" aria-hidden="true">{r?.outcome === "pass" ? "✓" : r?.outcome === "issue" ? "!" : ""}</span>{c.label}
        </a>
      {/each}
    </div>
  </section>

  {#if error}<p class="error">{error}</p>{/if}

  <div class="grid">
    {#if report}
      {#if report.battery}<BatteryCheck battery={report.battery} />{/if}
      {#if report.disk}<DiskCheck disk={report.disk} />{/if}
      <PixelCheck displays={report.displays} />
      <RefreshCheck display={main} />
    {:else if !error}
      <!-- The four system-read cards, at their usual size, while macOS answers. -->
      {#each [190, 120, 120, 150] as h, i (i)}<Skeleton height={h} radius={10} />{/each}
    {/if}
    <CameraCheck />
    <MicCheck />
    <SpeakerCheck />
    <div class="wide"><PointerCheck /></div>
  </div>
</div>

<style>
  .page {
    padding: 28px 32px 40px;
    display: grid;
    gap: 18px;
    max-width: 1080px;
  }
  h1 {
    font-size: 22px;
    font-weight: 600;
    margin: 0;
  }
  .sub {
    margin: 4px 0 0;
    color: var(--text-muted);
    font-size: 13px;
  }
  .summary {
    display: grid;
    gap: 10px;
  }
  .counts {
    display: flex;
    gap: 20px;
    font-size: 13px;
    color: var(--text-secondary);
  }
  .counts strong {
    color: var(--text-primary);
    font-size: 18px;
  }
  .pills {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 10px 3px 4px;
    border: 1px solid var(--border);
    border-radius: 999px;
    font-size: 12px;
    color: var(--text-secondary);
    text-decoration: none;
    background: var(--surface-1);
  }
  .dot {
    display: inline-grid;
    place-items: center;
    width: 15px;
    height: 15px;
    border-radius: 50%;
    border: 1px solid var(--baseline);
    font-size: 9px;
    font-weight: 700;
  }
  .pass .dot {
    background: var(--status-good);
    border-color: transparent;
    color: #fff;
  }
  .issue .dot {
    background: var(--status-warning);
    border-color: transparent;
    color: #0b0b0b;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 14px;
    align-items: start;
  }
  .wide {
    grid-column: 1 / -1;
  }
  .muted {
    color: var(--text-muted);
    font-size: 13px;
  }
  .error {
    color: var(--critical);
  }
</style>
