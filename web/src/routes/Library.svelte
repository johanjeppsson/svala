<script lang="ts">
  import { untrack } from 'svelte';
  import MovieCard from '../components/MovieCard.svelte';
  import SeriesCard from '../components/SeriesCard.svelte';
  import { all, api, client, errorMessage, type S } from '../lib/api/client';
  import { ui } from '../lib/ui.svelte';
  import { cached, remember } from '../lib/cache';
  import { navigate, route } from '../lib/router.svelte';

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

  // Genre chips: the library's genres, most common first. The chosen one is in the URL, so
  // going back to the page keeps it.
  const genre = $derived(new URLSearchParams(route.search).get('genre'));
  const genres = $derived.by(() => {
    const n = new Map<string, number>();
    for (const x of [...series, ...movies]) for (const g of x.genres) n.set(g, (n.get(g) ?? 0) + 1);
    // Genres with only a title or two are noise; the chosen one always shows.
    return [...n]
      .filter(([g, c]) => c >= 3 || g === genre)
      .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
      .map(([g]) => g);
  });
  const pick = (g: string | null) => navigate(`/library/${id}${g ? `?genre=${encodeURIComponent(g)}` : ''}`, true);

  const match = (x: { title: string; genres: string[] }) =>
    (!ui.filter || x.title.toLowerCase().includes(ui.filter.toLowerCase())) && (!genre || x.genres.includes(genre));
  const shownSeries = $derived(series.filter(match));
  const shownMovies = $derived(movies.filter(match));
</script>

<div class="page">
  {#if error}<div class="empty">{error}</div>{/if}
  {#if loaded && !series.length && !movies.length && !error}
    <div class="empty">Nothing in {library?.name ?? 'this library'} yet. New libraries appear once their first scan has run.</div>
  {/if}
  {#if genres.length > 1}
    <nav class="genres" aria-label="Genres">
      <button type="button" class="chip" class:on={!genre} onclick={() => pick(null)}>All</button>
      {#each genres as g (g)}
        <button type="button" class="chip" class:on={genre === g} onclick={() => pick(g)}>{g}</button>
      {/each}
    </nav>
  {/if}
  {#if genre && !shownSeries.length && !shownMovies.length}
    <div class="empty">Nothing matches.</div>
  {/if}
  {#if shownSeries.length}
    {#if shownMovies.length}<h3 class="section">Series</h3>{:else}<h3 class="section">{library?.name}</h3>{/if}
    <div class="posters">{#each shownSeries as s (s.id)}<SeriesCard series={s} />{/each}</div>
  {/if}
  {#if shownMovies.length}
    <h3 class="section">{shownSeries.length ? 'Movies' : library?.name}</h3>
    <div class="posters">{#each shownMovies as m (m.id)}<MovieCard movie={m} onchange={load} />{/each}</div>
  {/if}
</div>

<style>
  .genres { display: flex; gap: 8px; flex-wrap: wrap; margin: 4px 0 8px; }
  .chip { background: transparent; border: 1px solid var(--line); color: var(--dim); border-radius: 999px; padding: 5px 14px; font-size: 13px; }
  .chip:hover { color: var(--text); }
  .chip.on { color: var(--text); border-color: var(--accent); }
</style>
