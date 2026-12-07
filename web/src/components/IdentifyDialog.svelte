<script lang="ts">
  import Modal from './Modal.svelte';
  import { api, client, errorMessage, type S } from '../lib/api/client';
  import { toast } from '../lib/toast.svelte';

  let {
    kind,
    id,
    title,
    open,
    onclose,
    onchange,
  }: {
    kind: 'series' | 'movie';
    id: number;
    title: string;
    open: boolean;
    onclose: () => void;
    onchange?: () => void;
  } = $props();

  let match = $state<S['Match'] | null>(null);
  let results = $state<S['Candidate'][] | null>(null);
  let query = $state('');
  let year = $state<number | null>(null);
  let busy = $state(false);

  const base = $derived(kind === 'series' ? ('/api/v1/series/{id}/match' as const) : ('/api/v1/movies/{id}/match' as const));

  async function load() {
    try {
      match = await api(() => client.GET(base, { params: { path: { id } } }));
      query = match.search_title;
      year = match.search_year ?? null;
      results = null;
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
  $effect(() => {
    if (open) load();
  });

  async function run(what: string, f: () => Promise<S['Match']>) {
    busy = true;
    try {
      match = await f();
      toast(what);
      onchange?.();
    } catch (x) {
      toast(errorMessage(x), 'error');
    } finally {
      busy = false;
    }
  }

  const pick = (c: S['Candidate']) =>
    run(`Matched to ${c.title}`, () =>
      api(() =>
        kind === 'series'
          ? client.PUT('/api/v1/series/{id}/match', { params: { path: { id } }, body: { tmdb_id: c.tmdb_id } })
          : client.PUT('/api/v1/movies/{id}/match', { params: { path: { id } }, body: { tmdb_id: c.tmdb_id } }),
      ),
    );
  const auto = () =>
    run('Identified again', () =>
      api(() =>
        kind === 'series'
          ? client.POST('/api/v1/series/{id}/match/identify', { params: { path: { id } } })
          : client.POST('/api/v1/movies/{id}/match/identify', { params: { path: { id } } }),
      ),
    );
  const remove = () =>
    run('Match removed', () =>
      api(() =>
        kind === 'series'
          ? client.DELETE('/api/v1/series/{id}/match', { params: { path: { id } } })
          : client.DELETE('/api/v1/movies/{id}/match', { params: { path: { id } } }),
      ),
    );

  async function search(e: Event) {
    e.preventDefault();
    busy = true;
    try {
      const q = { query, year: year || undefined };
      const r = await api(() =>
        kind === 'series'
          ? client.GET('/api/v1/series/{id}/match/candidates', { params: { path: { id }, query: q } })
          : client.GET('/api/v1/movies/{id}/match/candidates', { params: { path: { id }, query: q } }),
      );
      results = r.items;
    } catch (x) {
      toast(errorMessage(x), 'error');
    } finally {
      busy = false;
    }
  }

  const STATUS: Record<S['MatchStatus'], string> = {
    pending: 'Not identified yet',
    matched: 'Matched',
    review: 'Needs review: several possible matches',
    not_found: 'Not matched',
  };
  const SOURCE: Record<S['MatchSource'], string> = {
    ids: 'by ids in the file names',
    search: 'by name',
    manual: 'by hand',
  };
</script>

<Modal {open} {onclose} title="Identify “{title}”" width={720}>
  {#if match}
    <div class="current">
      <div>
        <b>{STATUS[match.status]}</b>
        {#if match.status === 'matched' && match.source}<span class="dim">{SOURCE[match.source]}</span>{/if}
        {#if match.score != null && match.source === 'search'}<span class="dim small">· {Math.round(match.score * 100)}% confident</span>{/if}
        {#if match.tmdb_url}<a href={match.tmdb_url} target="_blank" rel="noreferrer" class="small">View on TMDB ↗</a>{/if}
      </div>
      <div class="dim small">
        The files say “{match.search_title}”{match.search_year ? ` (${match.search_year})` : ''}.
      </div>
      <div class="hstack">
        <button class="ghost" type="button" disabled={busy} onclick={auto}>Identify automatically</button>
        {#if match.status === 'matched'}
          <button class="ghost" type="button" disabled={busy} onclick={remove}>Remove match</button>
        {/if}
      </div>
    </div>

    <form class="hstack search" onsubmit={search}>
      <input bind:value={query} placeholder="Title, or an IMDb / TMDB link" aria-label="Title, or an IMDb or TMDB link or id" style="flex:1" />
      <input type="number" bind:value={year} placeholder="Year" aria-label="Year" style="width:90px" />
      <button disabled={busy || !query.trim()}>Search TMDB</button>
    </form>

    {@const list = results ?? match.candidates}
    {#if results && !results.length}
      <div class="empty">Nothing found. Try fewer words, the original title, or paste the IMDb or TMDB page's link.</div>
    {:else if list.length}
      {#if !results}<div class="dim small">Candidates from the last automatic search:</div>{/if}
      <div class="cands">
        {#each list as c (c.tmdb_id)}
          {@const chosen = match.tmdb_id === c.tmdb_id}
          <div class="cand" class:chosen>
            {#if c.poster_url}<img src={c.poster_url} alt="" loading="lazy" />{:else}<div class="noimg"></div>{/if}
            <div class="txt">
              <div><b>{c.title}</b> {#if c.year}<span class="dim">({c.year})</span>{/if}</div>
              {#if c.score != null}<div class="dim small">{Math.round(c.score * 100)}% fit</div>{/if}
              {#if c.overview}<div class="ov small dim">{c.overview}</div>{/if}
            </div>
            <button type="button" class={chosen ? 'ghost' : ''} disabled={busy || chosen} onclick={() => pick(c)}>
              {chosen ? 'Current' : 'Use this'}
            </button>
          </div>
        {/each}
      </div>
    {/if}
  {:else}
    <div class="dim">Loading…</div>
  {/if}
</Modal>

<style>
  .current { display: flex; flex-direction: column; gap: 6px; padding-bottom: 14px; border-bottom: 1px solid var(--line); }
  .current a { margin-left: 8px; }
  .search { margin: 14px 0; }
  .cands { display: flex; flex-direction: column; gap: 8px; max-height: 52vh; overflow: auto; margin-top: 6px; }
  .cand { display: flex; gap: 12px; align-items: center; padding: 8px; border-radius: 10px; border: 1px solid var(--line); }
  .cand.chosen { border-color: var(--accent); }
  .cand img, .noimg { width: 54px; aspect-ratio: 2 / 3; object-fit: cover; border-radius: 6px; background: var(--line); flex: none; }
  .txt { flex: 1; min-width: 0; }
  .ov { display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
</style>
