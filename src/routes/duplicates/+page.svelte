<script lang="ts">
  import { moveToTrash, openTrash, replaceWithClones, revealInFinder, undoCleanup } from "$lib/api";
  import { dupes } from "$lib/dupes.svelte";
  import { formatAgo, formatBytes, formatCount } from "$lib/format";
  import { scan } from "$lib/scan.svelte";
  import ConfirmDialog from "$lib/components/ConfirmDialog.svelte";

  type Action = "trash" | "clone";
  let confirming = $state<Action | null>(null);
  let busy = $state(false);
  let banner = $state<{ text: string; undoId?: number; failed: { path: string; reason: string }[] } | null>(null);
  let error = $state<string | null>(null);

  let report = $derived(dupes.report);
  let selectedFiles = $derived(report ? report.groups.flatMap((g) => g.files).filter((f) => dupes.selected.has(f.path)) : []);
  let selectedBytes = $derived(selectedFiles.reduce((s, f) => s + f.reclaimable, 0));
  let stageLabel = $derived(
    dupes.progress?.stage === 2 ? "Comparing full contents" : dupes.progress?.stage === 1 ? "Comparing beginnings and ends" : "Finding files of the same size",
  );

  const home = (p: string) => p.replace(/^\/Users\/[^/]+/, "~");
  const base = (p: string) => p.split("/").pop() ?? p;
  const dir = (p: string) => home(p.slice(0, p.lastIndexOf("/")));

  async function run(action: Action) {
    busy = true;
    error = null;
    try {
      const paths = selectedFiles.map((f) => f.path);
      if (action === "trash") {
        const r = await moveToTrash(paths);
        dupes.forget(r.moved.map((m) => m.path));
        banner = {
          text: `Moved ${formatCount(r.moved.length)} copies (${formatBytes(r.bytes)}) to the Trash. The space is freed when you empty the Trash.`,
          undoId: r.cleanupId ?? undefined,
          failed: r.failed,
        };
      } else {
        let bytes = 0;
        const replaced: string[] = [];
        const failed: { path: string; reason: string }[] = [];
        for (const g of report!.groups) {
          const extras = g.files.filter((f) => dupes.selected.has(f.path)).map((f) => f.path);
          if (extras.length === 0) continue;
          const r = await replaceWithClones(dupes.keep[g.hash], extras);
          bytes += r.bytes;
          replaced.push(...r.replaced.map((m) => m.path));
          failed.push(...r.failed);
        }
        dupes.forget(replaced);
        banner = {
          text: `Freed ${formatBytes(bytes)} by turning ${formatCount(replaced.length)} copies into clones. Every file is still where it was.`,
          failed,
        };
      }
      confirming = null;
      await scan.refresh();
    } catch (e) {
      error = String(e);
      confirming = null;
    } finally {
      busy = false;
    }
  }

  async function undo(id: number) {
    try {
      const r = await undoCleanup(id);
      banner = { text: `Put back ${formatCount(r.restored.length)} copies. Search again to see them.`, failed: r.failed };
    } catch (e) {
      error = String(e);
    }
  }
</script>

<div class="page">
  <header>
    <div>
      <h1>Duplicates</h1>
      <p class="sub">
        Exact, byte-for-byte copies of files over 1 MB in your documents, downloads, media and other folders. Files that
        apps manage themselves are left alone.
      </p>
    </div>
    {#if dupes.running}
      <button class="btn" onclick={() => dupes.cancel()}>Stop</button>
    {:else}
      <button class="btn primary" disabled={!scan.summary || scan.running} onclick={() => { banner = null; dupes.start(); }}>
        {report ? "Search again" : "Find duplicates"}
      </button>
    {/if}
  </header>

  {#if !scan.summary}<p class="muted">Scan your Mac first; duplicates are found among the files it found.</p>{/if}
  {#if dupes.error || error}<p class="error">{dupes.error ?? error}</p>{/if}

  {#if dupes.progress}
    <div class="card progress" aria-live="polite">
      <div class="meter">
        <span style:width="{dupes.progress.total ? (dupes.progress.done / dupes.progress.total) * 100 : 0}%"></span>
      </div>
      <div class="stats">
        <span><strong>{stageLabel}</strong></span>
        <span>{formatCount(dupes.progress.done)} of {formatCount(dupes.progress.total)} files</span>
        <span>{formatBytes(dupes.progress.bytesRead)} read</span>
      </div>
    </div>
  {/if}

  {#if banner}
    <div class="banner" role="status">
      <div>
        <strong>{banner.text}</strong>
        {#if banner.failed.length > 0}
          <details>
            <summary>{banner.failed.length} skipped</summary>
            <ul>{#each banner.failed as f (f.path)}<li>{home(f.path)}: {f.reason}</li>{/each}</ul>
          </details>
        {/if}
      </div>
      <div class="banner-actions">
        {#if banner.undoId !== undefined}
          <button class="btn" onclick={() => undo(banner!.undoId!)}>Undo</button>
          <button class="btn" onclick={() => openTrash()}>Open Trash</button>
        {/if}
      </div>
    </div>
  {/if}

  {#if report && !dupes.running}
    {#if report.groups.length === 0}
      <p class="muted">
        {banner ? "That's all of them." : `No duplicates found among ${formatCount(report.filesCompared)} same-size files.`}
      </p>
    {:else}
      <div class="toolbar">
        <div class="summary">
          <span class="big">{formatBytes(report.reclaimable)}</span>
          <span class="muted">in {formatCount(report.groups.length)} sets of duplicates</span>
        </div>
        <div class="actions">
          <span class="muted">Selected <strong>{formatBytes(selectedBytes)}</strong></span>
          <button
            class="btn"
            disabled={selectedFiles.length === 0}
            title="Keeps every file in place but makes the copies share disk space"
            onclick={() => (confirming = "clone")}
          >
            Replace with clones…
          </button>
          <button class="btn primary" disabled={selectedFiles.length === 0} onclick={() => (confirming = "trash")}>
            Move to Trash…
          </button>
        </div>
      </div>

      <section class="groups">
        {#each report.groups as g (g.hash)}
          <div class="group">
            <div class="group-head">
              <span class="name" title={base(dupes.keep[g.hash])}>{base(dupes.keep[g.hash])}</span>
              <span class="muted">{formatCount(g.files.length)} copies of {formatBytes(g.size)}</span>
              <span class="size">{formatBytes(g.reclaimable)} reclaimable</span>
            </div>
            <ul>
              {#each g.files as f (f.path)}
                {@const kept = dupes.keep[g.hash] === f.path}
                <li class:kept>
                  <label class="keep" title="Keep this copy">
                    <input type="radio" name="keep-{g.hash}" checked={kept} onchange={() => dupes.setKeep(g, f.path)} />
                    Keep
                  </label>
                  <input
                    type="checkbox"
                    aria-label="Remove {f.path}"
                    disabled={kept}
                    checked={!kept && dupes.selected.has(f.path)}
                    onchange={() => dupes.toggle(f.path)}
                  />
                  <span class="path" title={f.path}><span class="file">{base(f.path)}</span> <span class="muted">in {dir(f.path)}</span></span>
                  <span class="muted">{f.lastUsed ? `used ${formatAgo(f.lastUsed)}` : ""}</span>
                  <span class="size">{f.reclaimable === 0 && !kept ? "clone · 0 B" : formatBytes(f.bytes)}</span>
                  <button class="ghost" onclick={() => revealInFinder(f.path)}>Reveal</button>
                </li>
              {/each}
            </ul>
          </div>
        {/each}
      </section>
    {/if}
  {/if}
</div>

{#if confirming === "trash"}
  <ConfirmDialog
    title="Move {formatCount(selectedFiles.length)} copies to the Trash?"
    confirmLabel="Move to Trash"
    {busy}
    oncancel={() => (confirming = null)}
    onconfirm={() => run("trash")}
  >
    <p>One copy of each file stays where it is. <strong>{formatBytes(selectedBytes)}</strong> goes to the Trash, and you can put it back with Undo.</p>
  </ConfirmDialog>
{:else if confirming === "clone"}
  <ConfirmDialog
    title="Replace {formatCount(selectedFiles.length)} copies with clones?"
    confirmLabel="Replace with clones"
    {busy}
    oncancel={() => (confirming = null)}
    onconfirm={() => run("clone")}
  >
    <p>
      Every file stays where it is and opens as before, but the copies share one set of disk blocks, freeing
      <strong>{formatBytes(selectedBytes)}</strong>. Each copy is re-checked to be identical first.
    </p>
    <p class="muted">Editing one copy later doesn't change the others; macOS copies the changed part.</p>
  </ConfirmDialog>
{/if}

<style>
  .page {
    padding: 28px 32px 40px;
    display: grid;
    gap: 18px;
    max-width: 1080px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 24px;
  }
  h1 {
    font-size: 22px;
    font-weight: 600;
    margin: 0;
  }
  .sub {
    margin: 4px 0 0;
    color: var(--text-muted);
    font-size: 13px;
    max-width: 640px;
  }
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 14px 16px;
  }
  .progress {
    display: grid;
    gap: 8px;
  }
  /* Determinate: the file count is known up front. Track = lighter step of the fill. */
  .meter {
    height: 6px;
    background: var(--gridline);
    border-radius: 3px;
    overflow: hidden;
  }
  .meter span {
    display: block;
    height: 100%;
    background: var(--accent);
    border-radius: 3px;
    transition: width 0.25s;
  }
  .stats {
    display: flex;
    gap: 20px;
    font-size: 13px;
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }
  .toolbar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
    flex-wrap: wrap;
  }
  .summary {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  .big {
    font-size: 28px;
    font-weight: 600;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .actions strong {
    color: var(--text-primary);
  }
  .groups {
    display: grid;
    gap: 10px;
  }
  .group {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 10px 16px 6px;
  }
  .group-head {
    display: flex;
    align-items: baseline;
    gap: 12px;
    padding-bottom: 6px;
    border-bottom: 1px solid var(--gridline);
  }
  .group-head .name {
    font-weight: 600;
    font-size: 13px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }
  .group-head .size {
    margin-left: auto;
    font-size: 13px;
    white-space: nowrap;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    display: grid;
    grid-template-columns: 58px 18px minmax(0, 1fr) 130px 80px 60px;
    gap: 10px;
    align-items: center;
    font-size: 12px;
    padding: 6px 0;
  }
  li + li {
    border-top: 1px solid var(--gridline);
  }
  .keep {
    display: flex;
    gap: 4px;
    align-items: center;
    color: var(--text-muted);
  }
  .kept .keep {
    color: var(--text-primary);
    font-weight: 600;
  }
  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .file {
    color: var(--text-primary);
  }
  .size {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .muted {
    color: var(--text-muted);
    font-size: 12px;
  }
  .btn {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-primary);
    border-radius: 7px;
    padding: 6px 14px;
    white-space: nowrap;
  }
  .btn.primary {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: transparent;
    font-weight: 600;
  }
  .btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .ghost {
    border: 1px solid var(--border);
    background: transparent;
    color: var(--text-secondary);
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 12px;
    opacity: 0;
  }
  li:hover .ghost,
  .ghost:focus-visible {
    opacity: 1;
  }
  .banner {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    align-items: flex-start;
    font-size: 13px;
    color: var(--text-secondary);
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-left: 3px solid var(--status-good);
    border-radius: 8px;
    padding: 10px 14px;
  }
  .banner strong {
    color: var(--text-primary);
    font-weight: 500;
  }
  .banner ul {
    margin-top: 6px;
    padding-left: 18px;
    list-style: disc;
  }
  .banner li {
    display: list-item;
    padding: 0;
    border: none;
  }
  .banner-actions {
    display: flex;
    gap: 8px;
  }
  .error {
    color: var(--critical);
  }
</style>
