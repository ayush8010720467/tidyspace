<script lang="ts">
  import type { Display } from "$lib/api";
  import { hw } from "$lib/hw.svelte";
  import Card from "./Card.svelte";

  let { displays }: { displays: Display[] } = $props();

  const COLORS = [
    { name: "Black", value: "#000000", hint: "Look for bright dots" },
    { name: "White", value: "#ffffff", hint: "Look for dark dots" },
    { name: "Red", value: "#ff0000", hint: "Look for dots that aren't red" },
    { name: "Green", value: "#00ff00", hint: "Look for dots that aren't green" },
    { name: "Blue", value: "#0000ff", hint: "Look for dots that aren't blue" },
    { name: "Grey", value: "#808080", hint: "Look for uneven patches or bleeding at the edges" },
  ];

  let step = $state(-1); // -1 = not running
  let asking = $state(false);

  async function fullscreen(on: boolean) {
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().setFullscreen(on);
    } catch {
      // In a plain browser, the overlay alone still covers the window.
    }
  }

  async function start() {
    step = 0;
    await fullscreen(true);
  }

  async function stop(done: boolean) {
    step = -1;
    await fullscreen(false);
    asking = done;
  }

  function onKey(e: KeyboardEvent) {
    if (step < 0) return;
    e.preventDefault();
    if (e.key === "Escape") stop(false);
    else if (e.key === "ArrowLeft") step = Math.max(0, step - 1);
    else next();
  }

  function next() {
    if (step >= COLORS.length - 1) stop(true);
    else step++;
  }

  function answer(found: boolean) {
    asking = false;
    hw.set("pixels", found ? "issue" : "pass", found ? "You saw pixels that don't match. Note where, and contact Apple if they bother you." : "No stuck or dead pixels seen.");
  }
</script>

<svelte:window onkeydown={onKey} />

<Card id="pixels" title="Screen pixels" subtitle="Full-screen colours to spot dead or stuck pixels">
  <dl class="hw-facts">
    {#each displays as d (d.id)}
      <dt>{d.builtIn ? "Built-in display" : "External display"}{d.main ? " (main)" : ""}</dt>
      <dd>{d.widthPx} × {d.heightPx} px</dd>
    {/each}
  </dl>
  {#if asking}
    <p class="hw-ask">Did you see any dots that stayed a different colour?</p>
    <div class="hw-row">
      <button class="hw-btn" onclick={() => answer(false)}>No, it looked clean</button>
      <button class="hw-btn" onclick={() => answer(true)}>Yes, I saw some</button>
      <button class="hw-btn" onclick={start}>Run again</button>
    </div>
  {:else}
    <div class="hw-row">
      <button class="hw-btn primary" onclick={start}>Start pixel test</button>
      <span class="hw-ask">Click or press → for the next colour, Esc to stop.</span>
    </div>
  {/if}
</Card>

{#if step >= 0}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div class="overlay" style:background={COLORS[step].value} onclick={next} role="presentation">
    {#key step}
      <div class="label" class:dark={step === 1 || step === 3}>
        {COLORS[step].name} ({step + 1} of {COLORS.length}): {COLORS[step].hint}
      </div>
    {/key}
  </div>
{/if}

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 100;
    cursor: none;
  }
  .label {
    position: absolute;
    left: 50%;
    bottom: 32px;
    transform: translateX(-50%);
    color: #fff;
    font-size: 13px;
    opacity: 0;
    animation: hint 2.5s ease;
    pointer-events: none;
  }
  .label.dark {
    color: #000;
  }
  @keyframes hint {
    0%,
    70% {
      opacity: 0.9;
    }
    100% {
      opacity: 0;
    }
  }
</style>
