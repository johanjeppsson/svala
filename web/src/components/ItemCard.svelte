<script lang="ts">
  // A landscape card for an episode or movie (Continue watching, Next up).
  import type { S } from '../lib/api/client';
  import { epCode, episodeName, fmtTime } from '../lib/format';
  import Art from './Art.svelte';

  let { item }: { item: S['Item'] } = $props();
  const d = $derived(item.user_data);
  const pct = $derived(item.duration_seconds ? Math.min(100, (100 * d.position_seconds) / item.duration_seconds) : 0);
  const art = $derived(
    item.images.thumb ?? item.images.backdrop ?? item.series_images?.backdrop ?? item.series_images?.poster ?? item.images.poster,
  );
</script>

<a class="card plain" href="/play/{item.id}">
  <Art url={art} title={item.series_title ?? item.title} ratio="16 / 9" width={260}>
    {#if d.position_seconds > 0}
      <div class="bar over"><div style:width="{pct}%"></div></div>
    {/if}
  </Art>
  <div class="t">{item.series_title ?? item.title}</div>
  <div class="dim small">
    {#if item.series_title}{epCode(item)}{episodeName(item) ? ` · ${episodeName(item)}` : ''}{:else}{item.year ?? ''}{/if}
    {#if d.position_seconds > 0 && item.duration_seconds} · {fmtTime(item.duration_seconds - d.position_seconds)} left{/if}
  </div>
</a>

<style>
  .t { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; margin-top: 8px; }
  .small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .over { position: absolute; left: 0; right: 0; bottom: 0; border-radius: 0; height: 4px; }
</style>
