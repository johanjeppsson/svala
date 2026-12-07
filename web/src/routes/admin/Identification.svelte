<script lang="ts">
  import IdentifyDialog from '../../components/IdentifyDialog.svelte';
  import { all, api, client, errorMessage, type S } from '../../lib/api/client';
  import { toast } from '../../lib/toast.svelte';

  type Status = S['MatchStatus'];
  let summary = $state<S['MatchSummary'] | null>(null);
  let libraries = $state<S['Library'][]>([]);
  let status = $state<Status>('review');
  let entries = $state<S['MatchEntry'][]>([]);
  let loaded = $state(false);
  let editing = $state<S['MatchEntry'] | null>(null);

  async function load() {
    try {
      const st = status;
      [summary, entries, libraries] = await Promise.all([
        api(() => client.GET('/api/v1/matches/summary')),
        all((offset) => client.GET('/api/v1/matches', { params: { query: { status: st, offset, limit: 500 } } })),
        all((offset) => client.GET('/api/v1/libraries', { params: { query: { offset, limit: 500 } } })),
      ]);
      loaded = true;
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
  $effect(() => {
    void status;
    load();
  });

  async function identify(l: S['Library'], refresh: boolean) {
    try {
      await api(() => client.POST('/api/v1/libraries/{id}/identify', { params: { path: { id: l.id } }, body: { refresh } }));
      toast(`${refresh ? 'Refreshing' : 'Identifying'} ${l.name}: follow it under Jobs`);
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }

  const TABS: [Status, string][] = [
    ['review', 'To review'],
    ['not_found', 'Not matched'],
    ['matched', 'Matched'],
    ['pending', 'Not identified yet'],
  ];
</script>

<h2>Identification</h2>
<p class="dim">
  Series and movies are matched to <a href="https://www.themoviedb.org" target="_blank" rel="noreferrer">TMDB</a> by their file and
  folder names, for titles, plots, episode names and missing artwork. Matches that aren't clear-cut wait here for you to pick.
</p>

{#if summary && !summary.provider_configured}
  <div class="panel warn">Identification needs a TMDB access token. Add one under <a href="/admin/settings">Settings</a>.</div>
{/if}

{#if summary}
  <nav class="pills">
    {#each TABS as [k, label] (k)}
      <button type="button" class="pill" class:active={status === k} onclick={() => (status = k)}>
        {label} <span class="n">{summary[k]}</span>
      </button>
    {/each}
  </nav>
{/if}

<table class="list">
  <thead><tr><th>Title</th><th>Best candidate</th><th></th></tr></thead>
  <tbody>
    {#each entries as e (e.kind + e.id)}
      {@const best = e.match.candidates.find((c) => c.tmdb_id === e.match.tmdb_id) ?? e.match.candidates[0]}
      <tr>
        <td>
          <a href={e.kind === 'series' ? `/series/${e.id}` : `/play/${e.id}`}><b>{e.title}</b></a>
          <div class="dim small">
            {e.kind === 'series' ? 'Series' : 'Movie'} · files say “{e.match.search_title}”{e.match.search_year
              ? ` (${e.match.search_year})`
              : ''}
          </div>
        </td>
        <td class="small">
          {#if best}
            {best.title}{best.year ? ` (${best.year})` : ''}
            {#if best.score != null}<span class="dim">· {Math.round(best.score * 100)}%</span>{/if}
            {#if e.match.candidates.length > 1}<span class="dim">· {e.match.candidates.length - 1} more</span>{/if}
          {:else}<span class="dim">—</span>{/if}
        </td>
        <td><button class="ghost" type="button" onclick={() => (editing = e)}>{status === 'matched' ? 'Change…' : 'Identify…'}</button></td>
      </tr>
    {:else}
      {#if loaded}<tr><td colspan="3"><div class="empty">Nothing here.</div></td></tr>{/if}
    {/each}
  </tbody>
</table>

{#if libraries.length && summary?.provider_configured}
  <h3 class="section">Libraries</h3>
  <p class="dim small">
    Scans identify new files automatically. <b>Identify</b> retries what isn't matched yet; <b>Refresh</b> also fetches metadata
    again for everything matched (e.g. after changing the metadata language).
  </p>
  <div class="stack">
    {#each libraries as l (l.id)}
      <div class="hstack">
        <span style="min-width:180px">{l.name}</span>
        <button class="ghost" type="button" onclick={() => identify(l, false)}>Identify</button>
        <button class="ghost" type="button" onclick={() => identify(l, true)}>Refresh</button>
      </div>
    {/each}
  </div>
{/if}

{#if editing}
  <IdentifyDialog
    kind={editing.kind}
    id={editing.id}
    title={editing.title}
    open={!!editing}
    onclose={() => {
      editing = null;
      load();
    }}
  />
{/if}

<style>
  p { margin: 6px 0 18px; }
  .warn { margin-bottom: 16px; border-color: var(--accent); }
  .pills { display: flex; gap: 8px; flex-wrap: wrap; margin-bottom: 14px; }
  .pill { background: transparent; border: 1px solid var(--line); color: var(--dim); border-radius: 999px; padding: 6px 14px; }
  .pill.active { color: var(--text); border-color: var(--accent); }
  .n { opacity: 0.7; margin-left: 4px; }
</style>
