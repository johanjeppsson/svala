<script lang="ts">
  import WatchedToggle from '../components/WatchedToggle.svelte';
  import { all, api, client, errorMessage, type S } from '../lib/api/client';
  import { fmtTime, videoLabel } from '../lib/format';

  let { id }: { id: number } = $props();
  let show = $state<S['Series'] | null>(null);
  let episodes = $state<S['Item'][]>([]);
  let error = $state('');

  async function load() {
    try {
      [show, episodes] = await Promise.all([
        api(() => client.GET('/api/v1/series/{id}', { params: { path: { id } } })),
        all((offset) => client.GET('/api/v1/series/{id}/episodes', { params: { path: { id }, query: { offset, limit: 500 } } })),
      ]);
    } catch (x) {
      error = errorMessage(x);
    }
  }
  load();

  const seasons = $derived.by(() => {
    const m = new Map<string, S['Item'][]>();
    for (const e of episodes) {
      const k = e.season_number == null ? 'Unsorted' : `Season ${e.season_number}`;
      if (!m.has(k)) m.set(k, []);
      m.get(k)!.push(e);
    }
    return [...m];
  });
</script>

<div class="page">
  <a href="/" class="small">← TV</a>
  {#if error}<div class="empty">{error}</div>{/if}
  {#if show}
    <div class="hstack head">
      <h2>{show.title}</h2>
      {#if show.year}<span class="dim">{show.year}</span>{/if}
      <span class="spacer"></span>
      <span class="dim small">{show.played_episode_count}/{show.episode_count} watched</span>
      <WatchedToggle kind="series" id={show.id} played={show.played_episode_count === show.episode_count} onchange={load} />
    </div>
    {#if show.overview}<p class="dim overview">{show.overview}</p>{/if}
    {#each seasons as [name, eps] (name)}
      <h3 class="section">{name}</h3>
      <div class="eps">
        {#each eps as e (e.id)}
          <a class="ep" href="/play/{e.id}">
            <WatchedToggle kind="item" id={e.id} played={e.user_data.played} onchange={load} />
            <span class="n dim">{e.episode_number != null ? `E${String(e.episode_number).padStart(2, '0')}` : ''}</span>
            <span class="title">{e.title}</span>
            <span class="meta dim small">
              {#if e.user_data.position_seconds > 0}<span class="resume">{fmtTime(e.user_data.position_seconds)} in · </span>{/if}
              {e.probe_error ? '⚠ could not be analysed' : `${videoLabel(e.video)} · ${fmtTime(e.duration_seconds)}`}
            </span>
          </a>
        {/each}
      </div>
    {/each}
  {/if}
</div>

<style>
  .head { margin-top: 12px; gap: 14px; }
  .overview { max-width: 820px; }
  .eps { display: flex; flex-direction: column; }
  .ep { display: flex; gap: 14px; align-items: center; padding: 8px 10px; border-radius: 10px; color: var(--text); }
  .ep:hover, .ep:focus-visible { background: var(--panel); outline: none; }
  .n { width: 40px; font-variant-numeric: tabular-nums; }
  .title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .meta { margin-left: auto; white-space: nowrap; }
  .resume { color: var(--accent); }
</style>
