<script lang="ts">
  import ItemCard from '../components/ItemCard.svelte';
  import MovieCard from '../components/MovieCard.svelte';
  import SeriesCard from '../components/SeriesCard.svelte';
  import { api, client, errorMessage, type S } from '../lib/api/client';
  import { libraries } from '../lib/libraries.svelte';

  type Shelf = { library: S['Library']; series: S['Series'][]; movies: S['Item'][] };

  let cont = $state<S['Item'][]>([]);
  let next = $state<S['Item'][]>([]);
  let shelves = $state<Shelf[]>([]);
  let loaded = $state(false);
  let error = $state('');

  const SHELF = 24;

  async function load(libs: S['Library'][]) {
    try {
      const page = { params: { query: { limit: 20 } } };
      [cont, next, shelves] = await Promise.all([
        api(() => client.GET('/api/v1/me/continue-watching', page)).then((p) => p.items),
        api(() => client.GET('/api/v1/me/next-up', page)).then((p) => p.items),
        Promise.all(
          libs.map(async (library) => {
            const q = { params: { query: { library_id: library.id, limit: SHELF } } };
            const [series, movies] = await Promise.all([
              library.kind === 'movies' ? [] : api(() => client.GET('/api/v1/series', q)).then((p) => p.items),
              library.kind === 'tv' ? [] : api(() => client.GET('/api/v1/movies', q)).then((p) => p.items),
            ]);
            return { library, series, movies };
          }),
        ),
      ]);
    } catch (x) {
      error = errorMessage(x);
    }
    loaded = true;
  }
  $effect(() => {
    load(libraries.list);
  });
</script>

<div class="page">
  {#if error}<div class="empty">{error}</div>{/if}
  {#if cont.length}
    <h3 class="section">Continue watching</h3>
    <div class="row">{#each cont as i (i.id)}<ItemCard item={i} />{/each}</div>
  {/if}
  {#if next.length}
    <h3 class="section">Next up</h3>
    <div class="row">{#each next as i (i.id)}<ItemCard item={i} />{/each}</div>
  {/if}
  {#each shelves as sh (sh.library.id)}
    {#if sh.series.length || sh.movies.length}
      <h3 class="section"><a class="plain" href="/library/{sh.library.id}">{sh.library.name} ›</a></h3>
      <div class="row poster-row">
        {#each sh.series as s (s.id)}<SeriesCard series={s} />{/each}
        {#each sh.movies as m (m.id)}<MovieCard movie={m} />{/each}
      </div>
    {/if}
  {/each}
  {#if loaded && !libraries.list.length}
    <div class="empty">Nothing here yet. An admin can add a library under <a href="/admin/libraries">Admin → Libraries</a>.</div>
  {/if}
</div>
