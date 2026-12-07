<script lang="ts">
  import type { S } from '../lib/api/client';
  import { epCode, fmtTime } from '../lib/format';

  let { item }: { item: S['Item'] } = $props();
  const d = $derived(item.user_data);
  const pct = $derived(item.duration_seconds ? Math.min(100, (100 * d.position_seconds) / item.duration_seconds) : 0);
</script>

<a class="card" href="/play/{item.id}">
  <div class="t">{item.series_title ?? item.title}</div>
  <div class="dim small">
    {#if item.series_title}{epCode(item)} · {item.title}{:else}{item.year ?? ''}{/if}
  </div>
  {#if d.position_seconds > 0}
    <div class="bar" style="margin-top:10px"><div style:width="{pct}%"></div></div>
    <div class="dim small" style="margin-top:4px">{fmtTime(d.position_seconds)} of {fmtTime(item.duration_seconds)}</div>
  {/if}
</a>

<style>
  .t { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
</style>
