<script lang="ts">
  import Art from './Art.svelte';
  import type { S } from '../lib/api/client';

  let { series: s }: { series: S['Series'] } = $props();
</script>

<a class="card plain" href="/series/{s.id}">
  <Art url={s.images.poster} title={s.title}>
    {#if s.played_episode_count}
      <div class="bar over"><div style:width="{(100 * s.played_episode_count) / s.episode_count}%"></div></div>
    {/if}
  </Art>
  <div class="t">{s.title}</div>
  <div class="dim small">
    {s.year ?? ''}
    {s.year ? '·' : ''}
    {s.played_episode_count ? `${s.played_episode_count}/${s.episode_count} watched` : `${s.episode_count} episodes`}
  </div>
</a>

<style>
  .t { font-weight: 600; margin-top: 8px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .over { position: absolute; left: 0; right: 0; bottom: 0; border-radius: 0; }
</style>
