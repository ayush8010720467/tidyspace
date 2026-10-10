<script lang="ts">
  import { onMount, type Snippet } from "svelte";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { listen } from "@tauri-apps/api/event";
  import { takePendingScan } from "$lib/api";
  import { scan } from "$lib/scan.svelte";
  import { settings } from "$lib/settings.svelte";
  import Toasts from "$lib/components/Toasts.svelte";

  let { children }: { children: Snippet } = $props();

  const nav = [
    { href: "/", label: "Overview" },
    { href: "/explore", label: "Explore" },
    { href: "/clean", label: "Clean up" },
    { href: "/duplicates", label: "Duplicates" },
    { href: "/memory", label: "Memory" },
    { href: "/network", label: "Network" },
    { href: "/privacy", label: "Privacy" },
    { href: "/devices", label: "Devices" },
    { href: "/hardware", label: "Hardware check" },
    { href: "/settings", label: "Settings" },
  ];

  // "Scan Now" from the menu bar.
  async function runPendingScan() {
    if (await takePendingScan()) {
      if (page.url.pathname === "/welcome") await goto("/");
      scan.start();
    }
  }

  onMount(() => {
    scan.load();
    settings.load().then(() => {
      if (!settings.value?.onboarded && page.url.pathname !== "/welcome") goto("/welcome");
      runPendingScan();
    });
    const unlisten = listen("pending-scan", runPendingScan).catch(() => () => {});
    return () => {
      unlisten.then((f) => f());
    };
  });

  let chromeless = $derived(page.url.pathname === "/welcome");
</script>

<div class="app" class:chromeless>
  <nav>
    <div class="brand">TidySpace</div>
    {#each nav as item (item.href)}
      <a href={item.href} class:active={page.url.pathname === item.href}>{item.label}</a>
    {/each}
  </nav>
  <main>
    {@render children()}
  </main>
</div>
<Toasts />

<style>
  :root {
    color-scheme: light;
    --page: #f9f9f7;
    --surface-1: #fcfcfb;
    --sidebar: #f1f0ec;
    --text-primary: #0b0b0b;
    --text-primary-on-light: #0b0b0b;
    --text-secondary: #52514e;
    --text-muted: #898781;
    --gridline: #e1e0d9;
    --baseline: #c3c2b7;
    --border: rgba(11, 11, 11, 0.1);
    --accent: #2a78d6;
    --accent-ink: #ffffff;
    --critical: #d03b3b;
    --warning: #fab219;
    /* Status palette: fixed, never themed, always paired with an icon + label. */
    --status-good: #0ca30c;
    --status-warning: #fab219;
    --status-serious: #ec835a;

    /* Validated categorical palette, fixed order (see lib/categories.ts). */
    --series-1: #2a78d6;
    --series-2: #eb6834;
    --series-3: #1baf7a;
    --series-4: #eda100;
    --series-5: #e87ba4;
    --series-6: #008300;
    --series-7: #4a3aa7;
    --series-8: #e34948;
    /* Neutrals: context, never a series hue. Darkest to lightest = most to least specific. */
    --neutral-other: #a3a29c;
    --neutral-system: #c9c8c0;
    --neutral-free: #ebeae4;
    /* Sequential (one hue, light to dark = less to more), from the validated blue ramp. */
    --seq-1: #cde2fb;
    --seq-2: #9ec5f4;
    --seq-3: #5598e7;
    --seq-4: #256abf;
    --seq-5: #104281;

    font-family: system-ui, -apple-system, "Segoe UI", sans-serif;
    font-size: 14px;
    color: var(--text-primary);
    background: var(--page);
    -webkit-font-smoothing: antialiased;
  }
  @media (prefers-color-scheme: dark) {
    :root {
      color-scheme: dark;
      --page: #0d0d0d;
      --surface-1: #1a1a19;
      --sidebar: #141413;
      --text-primary: #ffffff;
      --text-secondary: #c3c2b7;
      --text-muted: #898781;
      --gridline: #2c2c2a;
      --baseline: #383835;
      --border: rgba(255, 255, 255, 0.1);
      --accent: #3987e5;
      --series-1: #3987e5;
      --series-2: #d95926;
      --series-3: #199e70;
      --series-4: #c98500;
      --series-5: #d55181;
      --series-6: #008300;
      --series-7: #9085e9;
      --series-8: #e66767;
      --neutral-other: #77766f;
      --neutral-system: #4d4c48;
      --neutral-free: #2c2c2a;
      /* On a dark surface "more" reads as brighter. */
      --seq-1: #184f95;
      --seq-2: #256abf;
      --seq-3: #3987e5;
      --seq-4: #6da7ec;
      --seq-5: #b7d3f6;
    }
  }
  :global(body) {
    margin: 0;
    background: var(--page);
    user-select: none;
    -webkit-user-select: none;
    cursor: default;
  }
  :global(button) {
    font: inherit;
    cursor: pointer;
  }
  .app {
    display: grid;
    grid-template-columns: 180px 1fr;
    height: 100vh;
  }
  .app.chromeless {
    grid-template-columns: 1fr;
  }
  .app.chromeless nav {
    display: none;
  }
  nav {
    background: var(--sidebar);
    border-right: 1px solid var(--border);
    padding: 20px 12px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .brand {
    font-weight: 700;
    font-size: 15px;
    padding: 0 10px 16px;
  }
  nav a {
    color: var(--text-secondary);
    text-decoration: none;
    padding: 6px 10px;
    border-radius: 6px;
  }
  nav a:hover {
    background: var(--border);
  }
  nav a.active {
    background: var(--accent);
    color: var(--accent-ink);
  }
  main {
    overflow: auto;
    min-width: 0;
    /* Reserve the scrollbar's width so pages don't shift sideways when it appears. */
    scrollbar-gutter: stable;
  }
</style>
