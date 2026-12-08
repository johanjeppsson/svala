<script lang="ts">
  import { untrack } from 'svelte';
  import MovieCard from '../components/MovieCard.svelte';
  import SeriesCard from '../components/SeriesCard.svelte';
  import { all, api, client, errorMessage, type S } from '../lib/api/client';
  import { ui } from '../lib/ui.svelte';
  import { cached, remember } from '../lib/cache';

  let { id }: { id: number } = $props();

  type Content = [S['Library'], S['Series'][], S['Item'][]];
  // Shown at once from the last visit, then refreshed.
  // The page is recreated for each id (see App.svelte), so reading it once is right.
  const last = cached<Content>(`library:${untrack(() => id)}`);
  let library = $state<S['Library'] | null>(last?.[0] ?? null);
  let series = $state<S['Series'][]>(last?.[1] ?? []);
  let movies = $state<S['Item'][]>(last?.[2] ?? []);
  let loaded = $state(!!last);
  let error = $state('');

  async function load() {
    try {
      const q = (offset: number) => ({ params: { query: { library_id: id, offset, limit: 500 } } });
      [library, series, movies] = remember<Content>(`library:${id}`, await Promise.all([
        api(() => client.GET('/api/v1/libraries/{id}', { params: { path: { id } } })),
        all((offset) => client.GET('/api/v1/series', q(offset))),
        all((offset) => client.GET('/api/v1/movies', q(offset))),
      ]));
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
