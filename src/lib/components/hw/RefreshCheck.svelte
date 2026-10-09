<script lang="ts">
  import type { Display } from "$lib/api";
  import { hw } from "$lib/hw.svelte";
  import Card from "./Card.svelte";

  let { display }: { display: Display | undefined } = $props();

  const DURATION = 3000;
  let running = $state(false);
  let x = $state(0);
  let measured = $state<{ fps: number; dropped: number; worstMs: number } | null>(null);
  let interrupted = $state(false);

  function run() {
    running = true;
    measured = null;
    interrupted = false;
    const intervals: number[] = [];
    let last = 0;
    let start = 0;
    const tick = (t: number) => {
      if (!start) start = t;
      else intervals.push(t - last);
      last = t;
      x = ((t - start) / 4) % 100; // moves steadily: judders show as jumps
      if (t - start < DURATION) requestAnimationFrame(tick);
      else finish(intervals);
    };
    requestAnimationFrame(tick);
  }

  function finish(intervals: number[]) {
    running = false;
    // macOS pauses drawing for windows that aren't visible; a stall that long is the
    // window being hidden or covered, not the screen. Don't blame the hardware for it.
    if (document.visibilityState !== "visible" || Math.max(...intervals) > 500) {
      interrupted = true;
      return;
    }
    const mean = intervals.reduce((s, v) => s + v, 0) / Math.max(1, intervals.length);
    const fps = 1000 / mean;
    const expected = 1000 / (display?.refreshHz ?? 60);
    const dropped = intervals.filter((v) => v > expected * 1.5).length / Math.max(1, intervals.length);
    measured = { fps, dropped, worstMs: Math.max(...intervals) };
    const target = display?.refreshHz ?? 60;
    if (fps >= target * 0.9 && dropped < 0.05)
      hw.set("refresh", "pass", `Smooth: ${fps.toFixed(0)} frames per second with ${(dropped * 100).toFixed(1)}% dropped.`);
    else
      hw.set(
        "refresh",
        "issue",
        `Got ${fps.toFixed(0)} of ${target.toFixed(0)} frames per second, ${(dropped * 100).toFixed(1)}% dropped. Close busy apps and run again; if it stays low, check Displays settings.`,
      );
  }
</script>

<Card id="refresh" title="Refresh rate" subtitle="Measures how smoothly the screen updates">
  {#if display}
    <dl class="hw-facts">
      <dt>Set to</dt><dd>{display.refreshHz.toFixed(0)} Hz</dd>
      <dt>Supports up to</dt><dd>{display.maxRefreshHz.toFixed(0)} Hz{display.maxRefreshHz > 60 ? " (ProMotion)" : ""}</dd>
      {#if measured}
        <dt>Measured</dt><dd>{measured.fps.toFixed(1)} fps · {(measured.dropped * 100).toFixed(1)}% dropped · slowest frame {measured.worstMs.toFixed(0)} ms</dd>
      {/if}
    </dl>
  {/if}
  {#if interrupted}
    <p class="hw-ask">The window was hidden or covered during the test, so it didn't count. Keep TidySpace in front and run it again.</p>
  {/if}
  <div class="strip" aria-hidden="true"><div class="block" style:left="{x}%" style:transform="translateX(-{x}%)"></div></div>
  <div class="hw-row">
    <button class="hw-btn primary" disabled={running} onclick={run}>{running ? "Measuring…" : "Measure"}</button>
    <span class="hw-ask">Watch the block: it should glide without jumps.</span>
  </div>
  {#if display && display.maxRefreshHz > 60}
    <p class="hw-ask">Apps' windows may be capped at 60 fps even on a 120 Hz screen; the hardware rate is shown above.</p>
  {/if}
</Card>

<style>
  .strip {
    position: relative;
    height: 28px;
    background: var(--gridline);
    border-radius: 4px;
    overflow: hidden;
  }
  .block {
    position: absolute;
    top: 0;
    width: 28px;
    height: 28px;
    border-radius: 4px;
    background: var(--accent);
    will-change: transform;
  }
</style>
