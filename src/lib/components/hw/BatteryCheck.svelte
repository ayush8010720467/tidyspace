<script lang="ts">
  import type { Battery } from "$lib/api";
  import { hw } from "$lib/hw.svelte";
  import Card from "./Card.svelte";

  let { battery }: { battery: Battery } = $props();

  // Apple treats a battery below 80% of its design capacity as consumed.
  const THRESHOLD = 80;
  const OK_CONDITIONS = ["Normal", "Good"];

  $effect(() => {
    const b = battery;
    const conditionOk = !b.condition || OK_CONDITIONS.includes(b.condition);
    if (b.permanentFailure) hw.set("battery", "issue", "The battery reports a permanent failure. Have it serviced.");
    else if (!conditionOk || b.healthPercent < THRESHOLD)
      hw.set(
        "battery",
        "issue",
        `It holds ${Math.round(b.healthPercent)}% of its original charge${b.condition ? ` and macOS says "${b.condition}"` : ""}. Expect shorter battery life; Apple can replace it.`,
      );
    else hw.set("battery", "pass", `Holds ${Math.round(b.healthPercent)}% of its original charge.`);
  });
</script>

<Card id="battery" title="Battery" subtitle={battery.condition ? `macOS says: ${battery.condition}` : ""}>
  <!-- Bullet chart: health against Apple's 80% service threshold. -->
  <div class="bullet" role="img" aria-label="Battery health {Math.round(battery.healthPercent)}% of original capacity; service threshold 80%">
    <div class="track">
      <div class="fill" class:low={battery.healthPercent < THRESHOLD} style:width="{battery.healthPercent}%"></div>
      <div class="target" style:left="{THRESHOLD}%"></div>
    </div>
    <div class="scale">
      <span>0%</span>
      <span class="target-label" style:left="{THRESHOLD}%">80% service level</span>
      <span>100%</span>
    </div>
  </div>
  <dl class="hw-facts">
    <dt>Health</dt>
    <dd><strong>{battery.healthPercent.toFixed(1)}%</strong> ({battery.maxCapacityMah.toLocaleString()} of {battery.designCapacityMah.toLocaleString()} mAh)</dd>
    <dt>Charge cycles</dt>
    <dd>{battery.cycleCount.toLocaleString()}{battery.designCycles ? ` of ${battery.designCycles.toLocaleString()} it's designed for` : ""}</dd>
    {#if battery.chargePercent !== null}<dt>Charge</dt><dd>{battery.chargePercent}%{battery.isCharging ? ", charging" : battery.onPower ? ", on power" : ", on battery"}</dd>{/if}
    {#if battery.temperatureC !== null}<dt>Temperature</dt><dd>{battery.temperatureC.toFixed(1)} °C</dd>{/if}
    {#if battery.adapterWatts}<dt>Charger</dt><dd>{battery.adapterWatts} W</dd>{/if}
  </dl>
</Card>

<style>
  .bullet {
    display: grid;
    gap: 4px;
  }
  .track {
    position: relative;
    height: 14px;
    background: var(--gridline);
    border-radius: 4px;
  }
  .fill {
    height: 100%;
    background: var(--accent);
    border-radius: 4px;
  }
  .fill.low {
    background: var(--status-warning);
  }
  .target {
    position: absolute;
    top: -4px;
    bottom: -4px;
    width: 2px;
    background: var(--text-primary);
    transform: translateX(-1px);
  }
  .scale {
    position: relative;
    display: flex;
    justify-content: space-between;
    font-size: 11px;
    color: var(--text-muted);
    height: 14px;
  }
  .target-label {
    position: absolute;
    transform: translateX(-50%);
    white-space: nowrap;
  }
</style>
