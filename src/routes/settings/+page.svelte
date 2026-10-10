<script lang="ts">
  import { openFullDiskAccess } from "$lib/api";
  import { settings } from "$lib/settings.svelte";
  import Skeleton from "$lib/components/Skeleton.svelte";

  const PERIODS = [
    { days: 90, label: "3 months" },
    { days: 180, label: "6 months" },
    { days: 365, label: "1 year" },
  ];
</script>

<div class="page">
  <h1>Settings</h1>

  {#if settings.value}
    {@const s = settings.value}
    <section class="card">
      <h2>Menu bar</h2>
      <label class="row">
        <span>
          Keep TidySpace in the menu bar when the window is closed
          <small>It uses very little memory there and keeps free space one click away.</small>
        </span>
        <input type="checkbox" checked={s.keepInMenuBar} onchange={(e) => settings.update({ keepInMenuBar: e.currentTarget.checked })} />
      </label>
      <label class="row">
        <span>Show free space next to the menu bar icon</span>
        <input type="checkbox" checked={s.menuBarFreeSpace} onchange={(e) => settings.update({ menuBarFreeSpace: e.currentTarget.checked })} />
      </label>
    </section>

    <section class="card">
      <h2>Clean up</h2>
      <div class="row">
        <span>
          Suggest files and downloads not used in
          <small>The starting point on the Clean up page; you can change it there too.</small>
        </span>
        <select value={s.staleDays} onchange={(e) => settings.update({ staleDays: Number(e.currentTarget.value) })}>
          {#each PERIODS as p (p.days)}<option value={p.days}>{p.label}</option>{/each}
        </select>
      </div>
    </section>

    <section class="card">
      <h2>Privacy & access</h2>
      <div class="row">
        <span>
          Full Disk Access
          <small>
            {settings.fda
              ? "On. TidySpace can size every folder in your home."
              : "Off. Mail, Messages and some app data can't be measured, so they count as system data."}
          </small>
        </span>
        {#if settings.fda}
          <span class="ok"><span class="dot" aria-hidden="true">✓</span>Allowed</span>
        {:else}
          <button class="btn" onclick={async () => { await openFullDiskAccess(); }}>Open System Settings</button>
        {/if}
      </div>
      <p class="note">
        TidySpace works entirely on your Mac. It doesn't upload file names, paths or contents, and it has no analytics.
      </p>
      {#if !settings.fda}
        <button class="link" onclick={() => settings.recheckAccess()}>I've turned it on: check again</button>
      {/if}
    </section>
  {:else}
    {#each [110, 70, 120] as h, i (i)}<Skeleton height={h} radius={10} />{/each}
  {/if}
</div>

<style>
  .page {
    padding: 28px 32px 40px;
    display: grid;
    gap: 16px;
    max-width: 720px;
  }
  h1 {
    font-size: 22px;
    font-weight: 600;
    margin: 0 0 4px;
  }
  h2 {
    font-size: 13px;
    margin: 0 0 6px;
    color: var(--text-secondary);
    font-weight: 600;
  }
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 14px 18px;
  }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 20px;
    padding: 8px 0;
    font-size: 13px;
  }
  .row + .row {
    border-top: 1px solid var(--gridline);
  }
  .row small {
    display: block;
    color: var(--text-muted);
    font-size: 12px;
    margin-top: 2px;
  }
  .note {
    font-size: 12px;
    color: var(--text-muted);
    margin: 8px 0 0;
  }
  .ok {
    display: inline-flex;
    gap: 6px;
    align-items: center;
    color: var(--text-secondary);
    white-space: nowrap;
  }
  .dot {
    display: inline-grid;
    place-items: center;
    width: 15px;
    height: 15px;
    border-radius: 50%;
    background: var(--status-good);
    color: #fff;
    font-size: 9px;
    font-weight: 700;
  }
  .btn {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-primary);
    border-radius: 7px;
    padding: 5px 12px;
    white-space: nowrap;
  }
  .link {
    border: none;
    background: none;
    color: var(--accent);
    padding: 6px 0 0;
    font-size: 12px;
  }
  select {
    font: inherit;
  }
</style>
