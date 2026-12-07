<script lang="ts">
  // Browse folders on the server and pick one.
  import { api, client, errorMessage, type S } from '../lib/api/client';

  let { value = $bindable('') }: { value: string } = $props();
  let listing = $state<S['DirectoryListing'] | null>(null);
  let error = $state('');

  async function open(path: string) {
    try {
      listing = await api(() => client.GET('/api/v1/system/directories', { params: { query: { path } } }));
      value = listing.path;
      error = '';
    } catch (x) {
      error = errorMessage(x);
    }
  }
  open(value || '/');

  const crumbs = $derived.by(() => {
    if (!listing) return [];
    const parts = listing.path.split('/').filter(Boolean);
    return [{ name: '/', path: '/' }, ...parts.map((p, i) => ({ name: p, path: '/' + parts.slice(0, i + 1).join('/') }))];
  });
</script>

<div class="picker">
  <div class="crumbs">
    {#each crumbs as c, i (c.path)}
      {#if i > 1}<span class="dim">/</span>{/if}
      <button type="button" class="link" onclick={() => open(c.path)}>{c.name}</button>
    {/each}
  </div>
  <div class="list">
    {#if listing?.parent}
      <button type="button" class="entry" onclick={() => open(listing!.parent!)}>↰ ..</button>
    {/if}
    {#each listing?.directories ?? [] as d (d.path)}
      <button type="button" class="entry" onclick={() => open(d.path)}>📁 {d.name}</button>
    {:else}
      <div class="dim small" style="padding:10px">No subfolders.</div>
    {/each}
  </div>
  <div class="err">{error}</div>
</div>

<style>
  .picker { border: 1px solid var(--line); border-radius: 10px; overflow: hidden; }
  .crumbs { display: flex; flex-wrap: wrap; gap: 4px; padding: 8px 12px; background: var(--panel-2); border-bottom: 1px solid var(--line); font-size: 13px; }
  .list { max-height: 260px; overflow-y: auto; display: flex; flex-direction: column; }
  .entry { background: none; color: var(--text); font-weight: 400; text-align: left; border-radius: 0; padding: 8px 12px; }
  .entry:hover, .entry:focus-visible { background: var(--panel-2); }
  .err { padding: 0 12px; }
</style>
