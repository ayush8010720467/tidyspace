<script lang="ts">
  let { label, value, note = "", hero = false }: { label: string; value: string; note?: string; hero?: boolean } =
    $props();
</script>

<div class="tile" class:hero>
  <div class="label">{label}</div>
  <div class="value">{value}</div>
  {#if note}<div class="note">{note}</div>{/if}
</div>

<style>
  .tile {
    display: grid;
    gap: 2px;
    align-content: start;
  }
  .label {
    color: var(--text-secondary);
    font-size: 13px;
  }
  .value {
    color: var(--text-primary);
    font-size: 22px;
    font-weight: 600;
  }
  .hero .value {
    font-size: 48px;
    line-height: 1.05;
    letter-spacing: -0.02em;
  }
  .note {
    color: var(--text-muted);
    font-size: 12px;
  }
</style>
