<script lang="ts">
  import type { Snippet } from "svelte";

  let {
    title,
    confirmLabel,
    oncancel,
    onconfirm,
    busy = false,
    children,
  }: {
    title: string;
    confirmLabel: string;
    oncancel: () => void;
    onconfirm: () => void;
    busy?: boolean;
    children: Snippet;
  } = $props();

  let dialog = $state<HTMLDialogElement>();
  $effect(() => {
    dialog?.showModal();
  });
</script>

<!-- Native <dialog>: focus trap, Esc to cancel, and no browser confirm() popups. -->
<dialog bind:this={dialog} oncancel={(e) => { e.preventDefault(); if (!busy) oncancel(); }}>
  <h2>{title}</h2>
  <div class="body">{@render children()}</div>
  <div class="actions">
    <button class="btn" onclick={oncancel} disabled={busy}>Cancel</button>
    <button class="btn primary" onclick={onconfirm} disabled={busy}>{busy ? "Working…" : confirmLabel}</button>
  </div>
</dialog>

<style>
  dialog {
    border: 1px solid var(--border);
    border-radius: 12px;
    background: var(--surface-1);
    color: var(--text-primary);
    padding: 22px 24px 18px;
    width: min(520px, 90vw);
    box-shadow: 0 20px 60px rgba(0, 0, 0, 0.25);
  }
  dialog::backdrop {
    background: rgba(0, 0, 0, 0.3);
  }
  h2 {
    margin: 0 0 10px;
    font-size: 16px;
  }
  .body {
    font-size: 13px;
    color: var(--text-secondary);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 18px;
  }
  .btn {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-primary);
    border-radius: 7px;
    padding: 6px 14px;
  }
  .btn.primary {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: transparent;
    font-weight: 600;
  }
  .btn:disabled {
    opacity: 0.6;
  }
</style>
