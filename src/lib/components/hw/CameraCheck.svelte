<script lang="ts">
  import { onDestroy } from "svelte";
  import { cameraHardware, openPrivacySettings, restartCameraService } from "$lib/api";
  import { hw } from "$lib/hw.svelte";
  import Card from "./Card.svelte";
  import { mediaError } from "./media";

  let video = $state<HTMLVideoElement>();
  let stream = $state<MediaStream | null>(null);
  let info = $state("");
  let error = $state<{ message: string; settings: boolean } | null>(null);
  /** The camera is on the USB bus but macOS offers no camera to apps: a stuck camera service. */
  let stuck = $state<string | null>(null);
  let restarting = $state(false);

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
      stuck = null;
      const name = (e as { name?: string })?.name;
      if (name === "NotFoundError" || name === "OverconstrainedError") {
        stuck = await cameraHardware().catch(() => null);
      }
      hw.set(
        "camera",
        "issue",
        stuck
          ? `${stuck} is connected, but macOS isn't making it available to apps, usually because its camera service is stuck.`
          : error.message,
      );
    }
  }

  async function restartService() {
    restarting = true;
    try {
      await restartCameraService();
      // macOS relaunches the service on demand; give it a moment, then try again.
      await new Promise((r) => setTimeout(r, 3000));
      await start();
    } catch (e) {
      if (String(e) !== "Cancelled") hw.set("camera", "issue", `Couldn't restart the camera service: ${e}`);
    } finally {
      restarting = false;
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
      <button class="hw-btn primary" disabled={restarting} onclick={start}>{error ? "Try again" : "Start camera"}</button>
      {#if error?.settings}<button class="hw-btn" onclick={() => openPrivacySettings("camera")}>Open Camera settings</button>{/if}
      {#if stuck}
        <button class="hw-btn" disabled={restarting} onclick={restartService}>{restarting ? "Restarting…" : "Restart camera service"}</button>
      {/if}
    </div>
    {#if stuck}
      <p class="hw-ask">
        Restarting the camera service asks for your password and fixes this most of the time. If it doesn't, restart
        the Mac. If the camera is still missing after a restart, run Apple Diagnostics (hold D while starting up).
      </p>
    {:else if error?.settings}
      <p class="hw-ask">{error.message}</p>
    {/if}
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
