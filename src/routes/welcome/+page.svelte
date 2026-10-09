<script lang="ts">
  import { onMount } from "svelte";
  import { goto } from "$app/navigation";
  import { openFullDiskAccess } from "$lib/api";
  import { scan } from "$lib/scan.svelte";
  import { settings } from "$lib/settings.svelte";

  // While access isn't granted, check again every 2 s so the page updates as soon as
  // the user flips the switch in System Settings.
  onMount(() => {
    const t = setInterval(() => {
      if (settings.fda === false) settings.recheckAccess();
    }, 2000);
    return () => clearInterval(t);
  });

  async function start() {
    await settings.update({ onboarded: true });
    await goto("/");
    scan.start();
  }
</script>

<div class="welcome">
  <h1>Welcome to TidySpace</h1>
  <p class="lead">See what's filling your Mac, clean it up safely, and find the apps that hog memory.</p>

  <ul class="points">
    <li><strong>Everything stays on your Mac.</strong> File names and paths are never sent anywhere.</li>
    <li><strong>Nothing is deleted.</strong> Cleanups go to the Trash and can be undone.</li>
    <li><strong>You choose.</strong> TidySpace suggests; it never removes anything on its own.</li>
  </ul>

  <section class="step" class:done={settings.fda}>
    <div class="step-head">
      <span class="badge" aria-hidden="true">{settings.fda ? "✓" : "1"}</span>
      <h2>{settings.fda ? "Full Disk Access is on" : "Allow Full Disk Access"}</h2>
    </div>
    {#if settings.fda}
      <p>TidySpace can see your whole home folder, including Mail, Messages and app caches.</p>
    {:else}
      <p>
        macOS keeps parts of your Library private until you allow it. Without access, TidySpace still works but can't
        size those folders, so it shows less you can clean up.
      </p>
      <ol>
        <li>Click <em>Open System Settings</em>.</li>
        <li>Turn on <strong>TidySpace</strong> in the list (add it with + if it's missing).</li>
        <li>Come back here. This page updates by itself.</li>
      </ol>
      <button class="btn" onclick={() => openFullDiskAccess()}>Open System Settings</button>
    {/if}
  </section>

  <div class="actions">
    <button class="btn primary" onclick={start}>Scan my Mac</button>
    {#if !settings.fda}
      <span class="muted">You can continue now and allow access later in Settings.</span>
    {/if}
  </div>
</div>

<style>
  .welcome {
    max-width: 560px;
    margin: 0 auto;
    padding: 56px 32px;
    display: grid;
    gap: 20px;
  }
  h1 {
    font-size: 28px;
    margin: 0;
  }
  .lead {
    color: var(--text-secondary);
    font-size: 15px;
    margin: 0;
  }
  .points {
    margin: 0;
    padding-left: 18px;
    color: var(--text-secondary);
    display: grid;
    gap: 6px;
    font-size: 13px;
  }
  .points strong {
    color: var(--text-primary);
  }
  .step {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 16px 18px;
    font-size: 13px;
    color: var(--text-secondary);
  }
  .step-head {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .step h2 {
    font-size: 15px;
    margin: 0;
    color: var(--text-primary);
  }
  .badge {
    display: inline-grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background: var(--accent);
    color: var(--accent-ink);
    font-size: 12px;
    font-weight: 700;
  }
  .done .badge {
    background: var(--status-good);
  }
  ol {
    padding-left: 18px;
    margin: 8px 0 12px;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .btn {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-primary);
    border-radius: 7px;
    padding: 7px 16px;
  }
  .btn.primary {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: transparent;
    font-weight: 600;
  }
  .muted {
    color: var(--text-muted);
    font-size: 12px;
  }
</style>
