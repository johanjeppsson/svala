<script lang="ts">
  import Art from '../components/Art.svelte';
  import ItemCard from '../components/ItemCard.svelte';
  import { all, api, client, errorMessage, type S } from '../lib/api/client';
  import { ui } from '../lib/ui.svelte';

  let series = $state<S['Series'][]>([]);
  let cont = $state<S['Item'][]>([]);
  let next = $state<S['Item'][]>([]);
  let loaded = $state(false);
  let error = $state('');

  async function load() {
    try {
      const page = { params: { query: { limit: 20 } } };
      [series, cont, next] = await Promise.all([
        all((offset) => client.GET('/api/v1/series', { params: { query: { offset, limit: 500 } } })),
        api(() => client.GET('/api/v1/me/continue-watching', page)).then((p) => p.items),
        api(() => client.GET('/api/v1/me/next-up', page)).then((p) => p.items),
      ]);
    } catch (x) {
      error = errorMessage(x);
    }
    loaded = true;
  }
  load();

  const filtered = $derived(
    ui.filter ? series.filter((s) => s.title.toLowerCase().includes(ui.filter.toLowerCase())) : series,
  );
</script>

<div class="page">
  {#if error}<div class="empty">{error}</div>{/if}
  {#if !ui.filter}
    {#if cont.length}
      <h3 class="section">Continue watching</h3>
      <div class="row">{#each cont as i (i.id)}<ItemCard item={i} />{/each}</div>
    {/if}
    {#if next.length}
      <h3 class="section">Next up</h3>
      <div class="row">{#each next as i (i.id)}<ItemCard item={i} />{/each}</div>
    {/if}
  {/if}
  <h3 class="section">Series</h3>
  {#if loaded && !series.length}
    <div class="empty">No series yet. An admin can add a library under <a href="/admin/libraries">Admin → Libraries</a>.</div>
  {/if}
  <div class="posters">
    {#each filtered as s (s.id)}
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
    {/each}
  </div>
</div>

<style>
  .t { font-weight: 600; margin-top: 8px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .over { position: absolute; left: 0; right: 0; bottom: 0; border-radius: 0; }
</style>
