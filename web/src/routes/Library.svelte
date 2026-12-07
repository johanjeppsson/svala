<script lang="ts">
  import MovieCard from '../components/MovieCard.svelte';
  import SeriesCard from '../components/SeriesCard.svelte';
  import { all, api, client, errorMessage, type S } from '../lib/api/client';
  import { ui } from '../lib/ui.svelte';

  let { id }: { id: number } = $props();

  let library = $state<S['Library'] | null>(null);
  let series = $state<S['Series'][]>([]);
  let movies = $state<S['Item'][]>([]);
  let loaded = $state(false);
  let error = $state('');

  async function load() {
    try {
      const q = (offset: number) => ({ params: { query: { library_id: id, offset, limit: 500 } } });
      [library, series, movies] = await Promise.all([
        api(() => client.GET('/api/v1/libraries/{id}', { params: { path: { id } } })),
        all((offset) => client.GET('/api/v1/series', q(offset))),
        all((offset) => client.GET('/api/v1/movies', q(offset))),
      ]);
    } catch (x) {
      error = errorMessage(x);
    }
    loaded = true;
  }
  load();

  const match = (t: string) => !ui.filter || t.toLowerCase().includes(ui.filter.toLowerCase());
  const shownSeries = $derived(series.filter((s) => match(s.title)));
  const shownMovies = $derived(movies.filter((m) => match(m.title)));
</script>

<div class="page">
  {#if error}<div class="empty">{error}</div>{/if}
  {#if loaded && !series.length && !movies.length && !error}
    <div class="empty">Nothing in {library?.name ?? 'this library'} yet. New libraries appear once their first scan has run.</div>
  {/if}
  {#if series.length}
    {#if movies.length}<h3 class="section">Series</h3>{:else}<h3 class="section">{library?.name}</h3>{/if}
    <div class="posters">{#each shownSeries as s (s.id)}<SeriesCard series={s} />{/each}</div>
  {/if}
  {#if movies.length}
    <h3 class="section">{series.length ? 'Movies' : library?.name}</h3>
    <div class="posters">{#each shownMovies as m (m.id)}<MovieCard movie={m} onchange={load} />{/each}</div>
  {/if}
</div>
