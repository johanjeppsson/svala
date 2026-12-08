<script lang="ts">
  import { untrack } from 'svelte';
  import Art from '../components/Art.svelte';
  import WatchedToggle from '../components/WatchedToggle.svelte';
  import IdentifyDialog from '../components/IdentifyDialog.svelte';
  import { isAdmin } from '../lib/session.svelte';
  import { sized } from '../lib/images';
  import { all, api, client, errorMessage, type S } from '../lib/api/client';
  import { episodeName, fmtTime, genresAndRating, videoLabel } from '../lib/format';
  import { cached, remember } from '../lib/cache';

  let { id }: { id: number } = $props();
  type Content = [S['Series'], S['Item'][]];
  // Shown at once from the last visit (e.g. coming back from the player), then refreshed.
  // The page is recreated for each id (see App.svelte), so reading it once is right.
  const last = cached<Content>(`series:${untrack(() => id)}`);
  let show = $state<S['Series'] | null>(last?.[0] ?? null);
  let episodes = $state<S['Item'][]>(last?.[1] ?? []);
  let error = $state('');
  let identifying = $state(false);

  async function load() {
    try {
      [show, episodes] = remember<Content>(`series:${id}`, await Promise.all([
        api(() => client.GET('/api/v1/series/{id}', { params: { path: { id } } })),
        all((offset) => client.GET('/api/v1/series/{id}/episodes', { params: { path: { id }, query: { offset, limit: 500 } } })),
      ]));
    } catch (x) {
      error = errorMessage(x);
    }
  }
  load();

  // Thumbnails only if the series has any, so a list without them stays compact.
  const withThumbs = $derived(episodes.some((e) => e.images.thumb));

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

{#if show?.images.backdrop}
  <div class="backdrop" style:background-image="url({sized(show.images.backdrop, 1920)})"></div>
{/if}
<div class="page front">
  <a href="/" class="small">← TV</a>
  {#if error}<div class="empty">{error}</div>{/if}
  {#if show}
    <div class="hero">
      <div class="poster"><Art url={show.images.poster} title={show.title} width={220} /></div>
      <div class="info">
        {#if show.images.logo}
          <h2 class="logo"><img src={sized(show.images.logo, 480)} alt={show.title} /></h2>
        {:else}
          <h2>{show.title}</h2>
        {/if}
        <div class="hstack">
          {#if show.year}<span class="dim">{show.year}</span>{/if}
          {#if genresAndRating(show)}<span class="dim">{genresAndRating(show)}</span>{/if}
          <span class="dim small">{show.played_episode_count}/{show.episode_count} watched</span>
          <WatchedToggle kind="series" id={show.id} played={show.played_episode_count === show.episode_count} onchange={load} />
          {#if isAdmin()}<button class="ghost small" type="button" onclick={() => (identifying = true)}>Identify…</button>{/if}
        </div>
        {#if show.overview}<p class="overview">{show.overview}</p>{/if}
      </div>
    </div>
    {#each seasons as [name, eps] (name)}
      <h3 class="section">{name}</h3>
      <div class="eps">
        {#each eps as e (e.id)}
          <a class="ep" href="/play/{e.id}">
            <WatchedToggle kind="item" id={e.id} played={e.user_data.played} onchange={load} />
            {#if withThumbs}
              <span class="thumb"><Art url={e.images.thumb} title="" ratio="16 / 9" width={128} /></span>
            {/if}
            <span class="n dim">{e.episode_number != null ? `E${String(e.episode_number).padStart(2, '0')}` : ''}</span>
            <span class="title">{episodeName(e) ?? `Episode ${e.episode_number ?? ""}`}</span>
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

{#if show && isAdmin()}
  <IdentifyDialog kind="series" id={show.id} title={show.title} open={identifying} onclose={() => (identifying = false)} onchange={load} />
{/if}

<style>
  .backdrop { position: absolute; inset: 0 0 auto 0; height: 520px; background-size: cover; background-position: center top; z-index: 0; opacity: .3; pointer-events: none;
    mask-image: linear-gradient(to bottom, black 30%, transparent); }
  .front { position: relative; z-index: 1; }
  .hero { display: flex; gap: 28px; margin: 16px 0 8px; align-items: flex-end; }
  .poster { width: 200px; flex: none; box-shadow: 0 12px 40px rgb(0 0 0 / .5); border-radius: 10px; }
  .info { display: flex; flex-direction: column; gap: 10px; min-width: 0; }
  .info h2 { margin: 0; }
  .logo img { max-width: 420px; max-height: 140px; display: block; }
  .overview { max-width: 820px; margin: 0; line-height: 1.5; }
  .thumb { width: 128px; flex: none; }
  @media (max-width: 640px) { .hero { flex-direction: column; align-items: flex-start; } .poster { width: 140px; } }
  .eps { display: flex; flex-direction: column; }
  .ep { display: flex; gap: 14px; align-items: center; padding: 8px 10px; border-radius: 10px; color: var(--text); }
  .ep:hover, .ep:focus-visible { background: var(--panel); outline: none; }
  .n { width: 40px; font-variant-numeric: tabular-nums; }
  .title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .meta { margin-left: auto; white-space: nowrap; }
  .resume { color: var(--accent); }
</style>
