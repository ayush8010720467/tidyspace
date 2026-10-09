<script lang="ts">
  import { onDestroy } from "svelte";
  import { hw } from "$lib/hw.svelte";
  import Card from "./Card.svelte";

  let ctx: AudioContext | null = null;
  let playing = $state<string | null>(null);
  let played = $state(new Set<string>());

  function audio(): AudioContext {
    ctx ??= new AudioContext();
    return ctx;
  }

  /** A gentle tone on one side (-1 left, 1 right, 0 both), with soft fades to avoid clicks. */
  function tone(name: string, pan: number, from: number, to: number, seconds: number) {
    const a = audio();
    const osc = a.createOscillator();
    const gain = a.createGain();
    const panner = a.createStereoPanner();
    const t = a.currentTime;
    osc.frequency.setValueAtTime(from, t);
    if (to !== from) osc.frequency.exponentialRampToValueAtTime(to, t + seconds);
    gain.gain.setValueAtTime(0, t);
    gain.gain.linearRampToValueAtTime(0.25, t + 0.05);
    gain.gain.setValueAtTime(0.25, t + seconds - 0.1);
    gain.gain.linearRampToValueAtTime(0, t + seconds);
    panner.pan.value = pan;
    osc.connect(gain).connect(panner).connect(a.destination);
    osc.start(t);
    osc.stop(t + seconds);
    playing = name;
    osc.onended = () => {
      playing = null;
      played = new Set([...played, name]);
    };
  }

  function answer(ok: boolean, which = "") {
    hw.set(
      "speakers",
      ok ? "pass" : "issue",
      ok ? "Both speakers play clearly." : `${which} Check the volume and Sound settings' balance; if it persists, the speaker may need repair.`,
    );
  }

  onDestroy(() => ctx?.close());
</script>

<Card id="speakers" title="Speakers" subtitle="Plays short tones; turn the volume up a little">
  <div class="hw-row">
    <button class="hw-btn" disabled={!!playing} onclick={() => tone("left", -1, 440, 440, 1.2)}>◀ Left</button>
    <button class="hw-btn" disabled={!!playing} onclick={() => tone("right", 1, 440, 440, 1.2)}>Right ▶</button>
    <button class="hw-btn" disabled={!!playing} onclick={() => tone("sweep", 0, 80, 12000, 6)}>Low-to-high sweep</button>
    {#if playing}<span class="hw-ask">Playing…</span>{/if}
  </div>
  <p class="hw-ask">The sweep should rise smoothly; buzzing or rattling at some pitch points to a damaged speaker.</p>
  {#if played.has("left") && played.has("right")}
    <p class="hw-ask">Did each tone come from the right side, without crackling?</p>
    <div class="hw-row">
      <button class="hw-btn" onclick={() => answer(true)}>Yes, both fine</button>
      <button class="hw-btn" onclick={() => answer(false, "The left speaker didn't sound right.")}>Left had a problem</button>
      <button class="hw-btn" onclick={() => answer(false, "The right speaker didn't sound right.")}>Right had a problem</button>
      <button class="hw-btn" onclick={() => answer(false, "The sweep buzzed or rattled.")}>Sweep rattled</button>
    </div>
  {/if}
</Card>
