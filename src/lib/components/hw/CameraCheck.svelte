<script lang="ts">
  import { onDestroy } from "svelte";
  import { openPrivacySettings } from "$lib/api";
  import { hw } from "$lib/hw.svelte";
  import Card from "./Card.svelte";
  import { mediaError } from "./media";

  let video = $state<HTMLVideoElement>();
  let stream = $state<MediaStream | null>(null);
  let info = $state("");
  let error = $state<{ message: string; settings: boolean } | null>(null);

  async function start() {
    error = null;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ video: true, audio: false });
      const track = stream.getVideoTracks()[0];
      const s = track.getSettings();
      info = `${track.label || "Camera"} · ${s.width ?? "?"}×${s.height ?? "?"}${s.frameRate ? ` at ${Math.round(s.frameRate)} fps` : ""}`;
      if (video) video.srcObject = stream;
    } catch (e) {
      error = mediaError(e, "camera");
      hw.set("camera", "issue", error.message);
    }
  }

  function stop() {
    stream?.getTracks().forEach((t) => t.stop());
    stream = null;
  }

  function answer(ok: boolean) {
    hw.set("camera", ok ? "pass" : "issue", ok ? `Working: ${info}.` : "The picture didn't look right. Clean the lens and check lighting; if it persists, it may need repair.");
    stop();
  }

  $effect(() => {
    if (video && stream) video.srcObject = stream;
  });
  onDestroy(stop);
</script>

<Card id="camera" title="Camera" subtitle="Live picture; nothing is recorded or saved">
  {#if stream}
    <!-- svelte-ignore a11y_media_has_caption -->
    <video bind:this={video} autoplay playsinline muted></video>
    <p class="hw-ask">{info}</p>
    <p class="hw-ask">Is the picture clear, with normal colours?</p>
    <div class="hw-row">
      <button class="hw-btn" onclick={() => answer(true)}>Yes, looks right</button>
      <button class="hw-btn" onclick={() => answer(false)}>No</button>
    </div>
  {:else}
    <div class="hw-row">
      <button class="hw-btn primary" onclick={start}>Start camera</button>
      {#if error?.settings}<button class="hw-btn" onclick={() => openPrivacySettings("camera")}>Open Camera settings</button>{/if}
    </div>
    {#if error}<p class="hw-ask">{error.message}</p>{/if}
  {/if}
</Card>

<style>
  video {
    width: 100%;
    max-height: 240px;
    border-radius: 8px;
    background: #000;
    object-fit: contain;
    transform: scaleX(-1); /* mirror, like a mirror */
  }
</style>
