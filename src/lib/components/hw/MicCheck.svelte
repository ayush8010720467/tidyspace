<script lang="ts">
  import { onDestroy } from "svelte";
  import { openPrivacySettings } from "$lib/api";
  import { hw } from "$lib/hw.svelte";
  import Card from "./Card.svelte";
  import { mediaError } from "./media";

  // Speech at a normal distance peaks well above this RMS level; silence stays below.
  const HEARD_LEVEL = 0.04;

  let stream = $state<MediaStream | null>(null);
  let level = $state(0);
  let peak = $state(0);
  let label = $state("");
  let recording = $state(false);
  let playbackUrl = $state<string | null>(null);
  let error = $state<{ message: string; settings: boolean } | null>(null);
  let ctx: AudioContext | null = null;
  let raf = 0;

  async function start() {
    error = null;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: true, video: false });
      label = stream.getAudioTracks()[0]?.label || "Microphone";
      ctx = new AudioContext();
      const analyser = ctx.createAnalyser();
      analyser.fftSize = 1024;
      ctx.createMediaStreamSource(stream).connect(analyser);
      const buf = new Float32Array(analyser.fftSize);
      const loop = () => {
        analyser.getFloatTimeDomainData(buf);
        const rms = Math.sqrt(buf.reduce((s, v) => s + v * v, 0) / buf.length);
        level = Math.min(1, rms * 6);
        peak = Math.max(peak, rms);
        if (peak >= HEARD_LEVEL && !hw.results.microphone) hw.set("microphone", "pass", `Picks up sound clearly (${label}).`);
        raf = requestAnimationFrame(loop);
      };
      loop();
    } catch (e) {
      error = mediaError(e, "microphone");
      hw.set("microphone", "issue", error.message);
    }
  }

  async function record() {
    if (!stream) return;
    recording = true;
    const rec = new MediaRecorder(stream);
    const chunks: Blob[] = [];
    rec.ondataavailable = (e) => chunks.push(e.data);
    rec.onstop = () => {
      if (playbackUrl) URL.revokeObjectURL(playbackUrl);
      playbackUrl = URL.createObjectURL(new Blob(chunks, { type: rec.mimeType }));
      recording = false;
    };
    rec.start();
    setTimeout(() => rec.stop(), 3000);
  }

  function stop() {
    cancelAnimationFrame(raf);
    stream?.getTracks().forEach((t) => t.stop());
    ctx?.close();
    ctx = null;
    stream = null;
    if (playbackUrl) URL.revokeObjectURL(playbackUrl);
    playbackUrl = null;
  }

  function finish(clear: boolean) {
    if (!clear) hw.set("microphone", "issue", "Playback didn't sound right. Check the input in Sound settings and that nothing covers the microphone.");
    else if (peak < HEARD_LEVEL) hw.set("microphone", "issue", "It barely picked anything up. Speak closer, or check the input level in Sound settings.");
    stop();
  }

  onDestroy(stop);
</script>

<Card id="microphone" title="Microphone" subtitle="Say something; recordings stay in memory and are discarded">
  {#if stream}
    <div class="meter" role="meter" aria-label="Input level" aria-valuenow={Math.round(level * 100)} aria-valuemin={0} aria-valuemax={100}>
      <span style:width="{level * 100}%"></span>
    </div>
    <p class="hw-ask">{label}{peak >= HEARD_LEVEL ? " · heard you" : " · waiting for sound…"}</p>
    <div class="hw-row">
      <button class="hw-btn" disabled={recording} onclick={record}>{recording ? "Recording 3 s…" : "Record 3 seconds"}</button>
      {#if playbackUrl}<audio controls src={playbackUrl}></audio>{/if}
    </div>
    {#if playbackUrl}
      <p class="hw-ask">Did the recording sound clear?</p>
      <div class="hw-row">
        <button class="hw-btn" onclick={() => finish(true)}>Yes</button>
        <button class="hw-btn" onclick={() => finish(false)}>No</button>
      </div>
    {:else}
      <button class="hw-btn" onclick={() => finish(true)}>Done</button>
    {/if}
  {:else}
    <div class="hw-row">
      <button class="hw-btn primary" onclick={start}>Start microphone</button>
      {#if error?.settings}<button class="hw-btn" onclick={() => openPrivacySettings("microphone")}>Open Microphone settings</button>{/if}
    </div>
    {#if error}<p class="hw-ask">{error.message}</p>{/if}
  {/if}
</Card>

<style>
  .meter {
    height: 10px;
    background: var(--gridline);
    border-radius: 5px;
    overflow: hidden;
  }
  .meter span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 0.06s linear;
  }
  audio {
    height: 32px;
  }
</style>
