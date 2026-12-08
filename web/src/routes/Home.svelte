<script lang="ts">
  import ItemCard from '../components/ItemCard.svelte';
  import MovieCard from '../components/MovieCard.svelte';
  import SeriesCard from '../components/SeriesCard.svelte';
  import { api, client, errorMessage, type S } from '../lib/api/client';
  import { libraries } from '../lib/libraries.svelte';
  import { toast } from '../lib/toast.svelte';
  import { cached, remember } from '../lib/cache';

  // The server decides the rows; every client shows the same ones.
  let home = $state<S['Home'] | null>(cached<S['Home']>('home') ?? null);
  let error = $state('');

  async function load() {
    try {
      home = remember('home', await api(() => client.GET('/api/v1/me/home', { params: { query: { limit: 24 } } })));
      error = '';
    } catch (x) {
      error = errorMessage(x);
    }
  }
  // Hidden at once; the server is told in the background, and Undo puts it back.
  async function hide(row: S['HomeRow'], item: S['Item']) {
    const params = { params: { path: { id: item.id } } };
    const at = row.entries.findIndex((e) => 'item' in e && e.item.id === item.id);
    if (at < 0) return;
    const entry = row.entries.splice(at, 1)[0]!;
    try {
      await api(() => client.PUT('/api/v1/me/items/{id}/hidden', params));
      toast(`Removed from ${row.title}`, 'ok', {
        label: 'Undo',
        run: async () => {
          row.entries.splice(at, 0, entry);
          await api(() => client.DELETE('/api/v1/me/items/{id}/hidden', params)).catch((x) => toast(errorMessage(x), 'error'));
        },
      });
    } catch (x) {
      row.entries.splice(at, 0, entry);
      toast(errorMessage(x), 'error');
    }
  }

  $effect(() => {
    void libraries.list; // reload when libraries change
    load();
  });
</script>

<div class="page">
  {#if error}<div class="empty">{error}</div>{/if}
  {#each (home?.rows ?? []).filter((r) => r.entries.length) as row (row.id)}
    <h3 class="section">
      {#if row.library_id != null}<a class="plain" href="/library/{row.library_id}">{row.title} ›</a>{:else}{row.title}{/if}
    </h3>
    <div class="row" class:poster-row={row.style === 'poster'}>
      {#each row.entries as e ('series' in e ? `s${e.series.id}` : `i${e.item.id}`)}
        {#if 'series' in e}
          <SeriesCard series={e.series} />
        {:else if row.style === 'poster'}
          <MovieCard movie={e.item} />
        {:else}
          <ItemCard item={e.item} onhide={row.can_hide ? () => hide(row, e.item) : undefined} hideLabel="Remove from {row.title}" />
        {/if}
      {/each}
    </div>
  {/each}
  {#if home && !home.rows.length}
    <div class="empty">Nothing here yet. An admin can add a library under <a href="/admin/libraries">Admin → Libraries</a>.</div>
  {/if}
</div>
