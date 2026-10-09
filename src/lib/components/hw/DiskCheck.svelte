<script lang="ts">
  import type { Disk } from "$lib/api";
  import { hw } from "$lib/hw.svelte";
  import Card from "./Card.svelte";

  let { disk }: { disk: Disk } = $props();

  $effect(() => {
    const s = disk.smartStatus.toLowerCase();
    if (s === "verified") hw.set("disk", "pass", "The drive's own self-monitoring (SMART) reports no problems.");
    else if (s.includes("fail")) hw.set("disk", "issue", "The drive reports it is failing. Back up now and have it checked.");
    else hw.set("disk", "pass", "This drive doesn't report SMART status; no problems detected.");
  });
</script>

<Card id="disk" title="Startup disk" subtitle={disk.model}>
  <dl class="hw-facts">
    <dt>Type</dt><dd>{disk.solidState ? "Solid-state (SSD)" : "Hard disk"}</dd>
    <dt>SMART status</dt><dd>{disk.smartStatus}</dd>
  </dl>
</Card>
