<script lang="ts">
  import ItemCard from '../components/ItemCard.svelte';
  import MovieCard from '../components/MovieCard.svelte';
  import SeriesCard from '../components/SeriesCard.svelte';
  import { api, client, errorMessage, type S } from '../lib/api/client';
  import { libraries } from '../lib/libraries.svelte';

  // The server decides the rows; every client shows the same ones.
  let home = $state<S['Home'] | null>(null);
  let error = $state('');

  async function load() {
    try {
      home = await api(() => client.GET('/api/v1/me/home', { params: { query: { limit: 24 } } }));
      error = '';
    } catch (x) {
      error = errorMessage(x);
    }
  }
  $effect(() => {
    void libraries.list; // reload when libraries change
    load();
  });
</script>

<div class="page">
  {#if error}<div class="empty">{error}</div>{/if}
  {#each home?.rows ?? [] as row (row.id)}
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
          <ItemCard item={e.item} />
        {/if}
      {/each}
    </div>
  {/each}
  {#if home && !home.rows.length}
    <div class="empty">Nothing here yet. An admin can add a library under <a href="/admin/libraries">Admin → Libraries</a>.</div>
  {/if}
</div>
