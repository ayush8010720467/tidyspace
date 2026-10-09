<script lang="ts">
  import { hw } from "$lib/hw.svelte";
  import Card from "./Card.svelte";

  type Task = "click" | "double" | "right" | "up" | "down" | "side" | "drag" | "pinch";
  const TASKS: { id: Task; label: string; optional?: boolean }[] = [
    { id: "click", label: "Click" },
    { id: "double", label: "Double-click" },
    { id: "right", label: "Right-click (or two-finger click)" },
    { id: "up", label: "Scroll up" },
    { id: "down", label: "Scroll down" },
    { id: "side", label: "Scroll sideways" },
    { id: "drag", label: "Click and drag" },
    { id: "pinch", label: "Pinch to zoom (trackpad only)", optional: true },
  ];

  let done = $state(new Set<Task>());
  let dragFrom: { x: number; y: number } | null = null;
  let ripple = $state<{ x: number; y: number; key: number } | null>(null);

  function mark(t: Task) {
    if (done.has(t)) return;
    done = new Set([...done, t]);
    if (TASKS.filter((x) => !x.optional).every((x) => done.has(x.id)))
      hw.set("pointer", "pass", `Every click, scroll and drag registered${done.has("pinch") ? ", and pinch works" : ""}.`);
  }

  function at(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    ripple = { x: e.clientX - r.left, y: e.clientY - r.top, key: Date.now() };
  }

  function wheel(e: WheelEvent) {
    e.preventDefault();
    if (e.ctrlKey) mark("pinch"); // macOS reports trackpad pinch as ctrl+wheel
    else if (Math.abs(e.deltaX) > Math.abs(e.deltaY)) mark("side");
    else if (e.deltaY < 0) mark("up");
    else if (e.deltaY > 0) mark("down");
  }

  function issue() {
    const missing = TASKS.filter((t) => !t.optional && !done.has(t.id)).map((t) => t.label.toLowerCase());
    hw.set("pointer", "issue", missing.length ? `Didn't register: ${missing.join(", ")}. Check Mouse/Trackpad settings, or try another surface or battery.` : "Something felt off. Check Mouse/Trackpad settings for tracking speed and gestures.");
  }
</script>

<Card id="pointer" title="Mouse & trackpad" subtitle="Do each action inside the box">
  <div class="layout">
    <!-- A pointer-only test surface by design: keyboard users skip this check. -->
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div
      class="pad"
      aria-label="Mouse and trackpad test area"
      onclick={(e) => { at(e); mark("click"); }}
      ondblclick={() => mark("double")}
      oncontextmenu={(e) => { e.preventDefault(); at(e); mark("right"); }}
      onmousedown={(e) => (dragFrom = { x: e.clientX, y: e.clientY })}
      onmousemove={(e) => {
        if (dragFrom && e.buttons === 1 && Math.hypot(e.clientX - dragFrom.x, e.clientY - dragFrom.y) > 40) mark("drag");
      }}
      onmouseup={() => (dragFrom = null)}
      onwheel={wheel}
    >
      {#if ripple}{#key ripple.key}<span class="ripple" style:left="{ripple.x}px" style:top="{ripple.y}px"></span>{/key}{/if}
      <span class="pad-hint">Test area</span>
    </div>
    <ul>
      {#each TASKS as t (t.id)}
        <li class:done={done.has(t.id)}><span class="tick" aria-hidden="true">{done.has(t.id) ? "✓" : ""}</span>{t.label}</li>
      {/each}
    </ul>
  </div>
  <div class="hw-row">
    <button class="hw-btn" onclick={issue}>Something didn't work</button>
    <button class="hw-btn" onclick={() => { done = new Set(); }}>Start over</button>
  </div>
</Card>

<style>
  .layout {
    display: grid;
    grid-template-columns: 1fr 220px;
    gap: 16px;
  }
  .pad {
    position: relative;
    min-height: 160px;
    border: 1px dashed var(--baseline);
    border-radius: 10px;
    overflow: hidden;
    user-select: none;
    -webkit-user-select: none;
  }
  .pad-hint {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    color: var(--text-muted);
    font-size: 12px;
    pointer-events: none;
  }
  .ripple {
    position: absolute;
    width: 24px;
    height: 24px;
    margin: -12px 0 0 -12px;
    border-radius: 50%;
    background: var(--accent);
    opacity: 0.5;
    animation: ripple 0.5s ease-out forwards;
    pointer-events: none;
  }
  @keyframes ripple {
    to {
      transform: scale(3);
      opacity: 0;
    }
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    font-size: 13px;
    display: grid;
    gap: 4px;
  }
  li {
    display: flex;
    gap: 8px;
    align-items: center;
    color: var(--text-secondary);
  }
  li.done {
    color: var(--text-primary);
  }
  .tick {
    display: inline-grid;
    place-items: center;
    width: 15px;
    height: 15px;
    border-radius: 50%;
    border: 1px solid var(--baseline);
    font-size: 9px;
    font-weight: 700;
    color: #fff;
  }
  li.done .tick {
    background: var(--status-good);
    border-color: transparent;
  }
</style>
