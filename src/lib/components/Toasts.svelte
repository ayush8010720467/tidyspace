<script lang="ts">
  import { toasts } from "$lib/toast.svelte";
</script>

<div class="toasts" aria-live="polite">
  {#each toasts.items as t (t.id)}
    <div class="toast {t.tone}" role="status">
      <span>{t.text}</span>
      <button aria-label="Dismiss" onclick={() => toasts.dismiss(t.id)}>×</button>
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    right: 20px;
    bottom: 20px;
    z-index: 50;
    display: grid;
    gap: 8px;
    width: min(380px, calc(100vw - 40px));
    pointer-events: none;
  }
  .toast {
    pointer-events: auto;
    display: flex;
    gap: 12px;
    justify-content: space-between;
    align-items: flex-start;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-left: 3px solid var(--status-good);
    border-radius: 8px;
    padding: 10px 12px;
    font-size: 13px;
    color: var(--text-primary);
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.18);
    animation: in 0.18s ease-out;
  }
  .toast.error {
    border-left-color: var(--critical);
  }
  button {
    border: none;
    background: none;
    color: var(--text-muted);
    font-size: 16px;
    line-height: 1;
  }
  @keyframes in {
    from {
      opacity: 0;
      transform: translateY(6px);
    }
  }
</style>
