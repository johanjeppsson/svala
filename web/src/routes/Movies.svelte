<script lang="ts">
  import Art from '../components/Art.svelte';
  import WatchedToggle from '../components/WatchedToggle.svelte';
  import { all, client, errorMessage, type S } from '../lib/api/client';
  import { fmtTime, videoLabel } from '../lib/format';
  import { ui } from '../lib/ui.svelte';

  let movies = $state<S['Item'][]>([]);
  let loaded = $state(false);
  let error = $state('');

  async function load() {
    try {
      movies = await all((offset) => client.GET('/api/v1/movies', { params: { query: { offset, limit: 500 } } }));
    } catch (x) {
      error = errorMessage(x);
    }
    loaded = true;
  }
  load();

  const filtered = $derived(
    ui.filter ? movies.filter((m) => m.title.toLowerCase().includes(ui.filter.toLowerCase())) : movies,
  );
</script>

<div class="page">
  <h3 class="section">Movies</h3>
  {#if error}<div class="empty">{error}</div>{/if}
  {#if loaded && !movies.length}
    <div class="empty">No movies yet. An admin can add a library under <a href="/admin/libraries">Admin → Libraries</a>.</div>
  {/if}
  <div class="posters">
    {#each filtered as m (m.id)}
      <a class="card plain" href="/play/{m.id}">
        <Art url={m.images.poster} title={m.title}>
          <div class="toggle"><WatchedToggle kind="item" id={m.id} played={m.user_data.played} onchange={load} /></div>
          {#if m.user_data.position_seconds > 0 && m.duration_seconds}
            <div class="bar over"><div style:width="{(100 * m.user_data.position_seconds) / m.duration_seconds}%"></div></div>
          {/if}
        </Art>
        <div class="t">{m.title}</div>
        <div class="dim small">
          {[m.year, videoLabel(m.video), m.duration_seconds ? fmtTime(m.duration_seconds) : null].filter(Boolean).join(' · ')}
        </div>
      </a>
    {/each}
  </div>
</div>

<style>
  .t { font-weight: 600; margin-top: 8px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .over { position: absolute; left: 0; right: 0; bottom: 0; border-radius: 0; }
  .toggle { position: absolute; top: 6px; right: 6px; background: rgb(13 15 20 / .7); border-radius: 50%; }
</style>
