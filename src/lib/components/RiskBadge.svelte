<script lang="ts">
  import type { Risk } from "$lib/api";

  let { risk }: { risk: Risk } = $props();

  // Status colors always travel with an icon and a label, never color alone.
  const META: Record<Risk, { label: string; icon: string }> = {
    safe: { label: "Safe", icon: "✓" },
    review: { label: "Review", icon: "!" },
    careful: { label: "Careful", icon: "▲" },
  };
</script>

<span class="badge {risk}"><span class="icon" aria-hidden="true">{META[risk].icon}</span>{META[risk].label}</span>

<style>
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 12px;
    color: var(--text-secondary);
    white-space: nowrap;
  }
  .icon {
    display: inline-grid;
    place-items: center;
    width: 15px;
    height: 15px;
    border-radius: 50%;
    font-size: 9px;
    font-weight: 700;
    color: #fff;
  }
  .safe .icon {
    background: var(--status-good);
  }
  .review .icon {
    background: var(--status-warning);
    color: #0b0b0b;
  }
  .careful .icon {
    background: var(--status-serious);
    color: #0b0b0b;
  }
</style>
