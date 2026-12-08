<script lang="ts">
  // PROTOTYPE (not for merging): three ways to browse a library instead of a wall of posters.
  import Art from '../../components/Art.svelte';
  import { all, client, errorMessage, type S } from '../../lib/api/client';
  import { libraries } from '../../lib/libraries.svelte';
  import { sized } from '../../lib/images';
  import { fmtTime } from '../../lib/format';

  type Entry = {
    key: string;
    title: string;
    year: number | null;
    overview: string | null;
    poster: string | null;
    backdrop: string | null;
    href: string;
    minutes: number | null;
    started: boolean;
    watched: boolean;
    plays: number;
    detail: string;
  };

  let libId = $state<number | null>(null);
  let view = $state<'rows' | 'spotlight' | 'few'>('rows');
  let entries = $state<Entry[]>([]);
  let error = $state('');
  let loading = $state(false);

  $effect(() => {
    const first = libraries.list[0];
    if (libId == null && first) libId = first.id;
  });
  $effect(() => {
    if (libId != null) load(libId);
  });

  async function load(id: number) {
    loading = true;
    try {
      const q = (offset: number) => ({ params: { query: { library_id: id, offset, limit: 500 } } });
      const [series, movies] = await Promise.all([
        all((o) => client.GET('/api/v1/series', q(o))),
        all((o) => client.GET('/api/v1/movies', q(o))),
      ]);
      entries = [
        ...series.map((s: S['Series']) => ({
          key: `s${s.id}`,
          title: s.title,
          year: s.year ?? null,
          overview: s.overview ?? null,
          poster: s.images.poster ?? null,
          backdrop: s.images.backdrop ?? null,
          href: `/series/${s.id}`,
          minutes: null,
          started: s.played_episode_count > 0 && s.played_episode_count < s.episode_count,
          watched: s.episode_count > 0 && s.played_episode_count === s.episode_count,
          plays: s.played_episode_count,
          detail: `${s.episode_count} episode${s.episode_count === 1 ? '' : 's'}`,
        })),
        ...movies.map((m: S['Item']) => ({
          key: `m${m.id}`,
          title: m.title,
          year: m.year ?? null,
          overview: m.overview ?? null,
          poster: m.images.poster ?? null,
          backdrop: m.images.backdrop ?? null,
          href: `/play/${m.id}`,
          minutes: m.duration_seconds ? Math.round(m.duration_seconds / 60) : null,
          started: m.user_data.position_seconds > 0 && !m.user_data.played,
          watched: m.user_data.played,
          plays: m.user_data.play_count,
          detail: m.duration_seconds ? fmtTime(m.duration_seconds) : '',
        })),
      ];
      error = '';
    } catch (x) {
      error = errorMessage(x);
    }
    loading = false;
  }

  // A stable "shuffle" that changes daily, so suggestions vary without jumping on every reload.
  const day = Math.floor(Date.now() / 86_400_000);
  const mix = (e: Entry) => {
    let h = day;
    for (const c of e.key) h = (h * 31 + c.charCodeAt(0)) | 0;
    return h;
  };
  const mixed = (list: Entry[]) => [...list].sort((a, b) => mix(a) - mix(b));

  // ---- A: rows that mean something
  const rows = $derived.by(() => {
    const out: { title: string; items: Entry[] }[] = [];
    const add = (title: string, items: Entry[], min = 1) => {
      if (items.length >= min) out.push({ title, items: items.slice(0, 14) });
    };
    add('Started', entries.filter((e) => e.started));
    add('Not watched yet', mixed(entries.filter((e) => !e.watched && !e.started)));
    add('Short, under 30 minutes', mixed(entries.filter((e) => e.minutes != null && e.minutes < 30)), 3);
    add('An evening film, under 1 h 45', mixed(entries.filter((e) => e.minutes != null && e.minutes >= 60 && e.minutes <= 105)), 3);
    const decades = new Map<number, Entry[]>();
    for (const e of entries) if (e.year) decades.set(Math.floor(e.year / 10) * 10, [...(decades.get(Math.floor(e.year / 10) * 10) ?? []), e]);
    for (const [d, list] of [...decades].sort((a, b) => b[0] - a[0])) add(`From the ${d}s`, mixed(list), 4);
    add('Watch again', mixed(entries.filter((e) => e.watched)), 3);
    return out;
  });

  // ---- B: spotlight
  const strip = $derived([...entries.filter((e) => e.started), ...mixed(entries.filter((e) => !e.started))]);
  let spot = $state(0);
  const current = $derived(strip[Math.min(spot, strip.length - 1)]);
  function key(e: KeyboardEvent) {
    if (view !== 'spotlight') return;
    if (e.key === 'ArrowRight') spot = Math.min(strip.length - 1, spot + 1);
    else if (e.key === 'ArrowLeft') spot = Math.max(0, spot - 1);
    else return;
    e.preventDefault();
    document.getElementById(`strip-${spot}`)?.scrollIntoView({ inline: 'center', block: 'nearest', behavior: 'smooth' });
  }

  // ---- C: a few big choices
  let showAll = $state(false);
  const few = $derived.by(() => {
    const started = entries.filter((e) => e.started);
    const loved = [...entries].filter((e) => !e.started && e.plays > 0).sort((a, b) => b.plays - a.plays);
    const fresh = mixed(entries.filter((e) => e.plays === 0 && !e.started));
    const seen = new Set<string>();
    return [...started, ...loved.slice(0, 4), ...fresh]
      .filter((e) => !seen.has(e.key) && seen.add(e.key))
      .slice(0, 8);
  });
</script>

<svelte:window onkeydown={key} />

<div class="page">
  <div class="lab-note">Prototype: three ways to browse one library. Nothing here is final.</div>
  <div class="hstack bar-top">
    {#each libraries.list as l (l.id)}
      <button type="button" class="pill" class:active={libId === l.id} onclick={() => ((libId = l.id), (spot = 0), (showAll = false))}>{l.name}</button>
    {/each}
    <span class="spacer"></span>
    <button type="button" class="pill" class:active={view === 'rows'} onclick={() => (view = 'rows')}>A · Rows</button>
    <button type="button" class="pill" class:active={view === 'spotlight'} onclick={() => (view = 'spotlight')}>B · Spotlight</button>
    <button type="button" class="pill" class:active={view === 'few'} onclick={() => (view = 'few')}>C · A few big choices</button>
  </div>
  {#if error}<div class="empty">{error}</div>{/if}
  {#if loading && !entries.length}<div class="dim">Loading…</div>{/if}

  {#if view === 'rows'}
    {#each rows as r (r.title)}
      <h3 class="section">{r.title}</h3>
      <div class="row poster-row">
        {#each r.items as e (e.key)}
          <a class="card plain" href={e.href}>
            <Art url={e.poster} title={e.title} width={150} />
            <div class="t">{e.title}</div>
            <div class="dim small">{[e.year, e.detail].filter(Boolean).join(' · ')}</div>
          </a>
        {/each}
      </div>
    {/each}
    <p class="dim small">Everything A–Z stays one click away (the current library page).</p>
  {:else if view === 'spotlight' && current}
    <section class="spot">
      {#if current.backdrop}<img class="bg" src={sized(current.backdrop, 1280)} alt="" />{/if}
      <div class="shade"></div>
      <div class="info">
        <h1>{current.title}</h1>
        <div class="dim">
          {[current.year, current.detail, current.started ? 'Started' : current.watched ? 'Watched' : null].filter(Boolean).join(' · ')}
        </div>
        {#if current.overview}<p>{current.overview}</p>{/if}
        <a class="btn" href={current.href}>{current.href.startsWith('/play') ? (current.started ? 'Resume' : 'Play') : 'Open'}</a>
        <div class="dim small hint">← → to browse · {spot + 1} of {strip.length}</div>
      </div>
    </section>
    <div class="strip">
      {#each strip as e, i (e.key)}
        <button id="strip-{i}" type="button" class="thumb" class:on={i === spot} onclick={() => (spot = i)} onfocus={() => (spot = i)}>
          <Art url={e.poster} title={e.title} width={90} />
        </button>
      {/each}
    </div>
  {:else if view === 'few'}
    <div class="few">
      {#each few as e (e.key)}
        <a class="big" href={e.href}>
          <Art url={e.poster} title={e.title} width={260} />
          <div class="t">{e.title}</div>
        </a>
      {/each}
    </div>
    <div class="more">
      <button type="button" class="ghost" onclick={() => (showAll = !showAll)}>{showAll ? 'Fewer' : `More… (${entries.length})`}</button>
    </div>
    {#if showAll}
      <div class="posters">
        {#each entries as e (e.key)}
          <a class="card plain" href={e.href}><Art url={e.poster} title={e.title} width={150} /><div class="t">{e.title}</div></a>
        {/each}
      </div>
    {/if}
    <p class="dim small">
      Picks: whatever's started, the most watched, then a few new ones that change daily. For a kids profile a parent could pin the
      favourites instead.
    </p>
  {/if}
</div>

<style>
  .lab-note { background: #2a2140; color: #cdb8ff; border-radius: 9px; padding: 8px 14px; font-size: 13px; margin-bottom: 14px; }
  .bar-top { flex-wrap: wrap; margin-bottom: 8px; }
  .pill { background: transparent; border: 1px solid var(--line); color: var(--dim); border-radius: 999px; padding: 6px 14px; font-weight: 500; }
  .pill.active { color: var(--text); border-color: var(--accent); }
  .t { font-weight: 600; margin-top: 8px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .spot { position: relative; height: 58vh; min-height: 360px; border-radius: var(--radius); overflow: hidden; margin-top: 10px; }
  .spot .bg { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  .shade { position: absolute; inset: 0; background: linear-gradient(90deg, var(--bg) 0%, rgba(13, 15, 20, 0.85) 38%, rgba(13, 15, 20, 0.1) 75%); }
  .info { position: absolute; left: 40px; bottom: 36px; max-width: 560px; display: flex; flex-direction: column; gap: 10px; align-items: flex-start; }
  .info h1 { font-size: 40px; }
  .info p { margin: 0; display: -webkit-box; -webkit-line-clamp: 4; line-clamp: 4; -webkit-box-orient: vertical; overflow: hidden; }
  .hint { margin-top: 4px; }
  .strip { display: flex; gap: 10px; overflow-x: auto; padding: 14px 2px; scrollbar-width: thin; }
  .thumb { flex: none; width: 90px; padding: 0; background: none; border: 2px solid transparent; border-radius: 10px; opacity: 0.55; transition: opacity 0.15s, border-color 0.15s; }
  .thumb.on { opacity: 1; border-color: var(--accent); }
  .few { display: grid; grid-template-columns: repeat(4, minmax(0, 260px)); gap: 28px; justify-content: center; margin-top: 18px; }
  .big { color: var(--text); text-align: center; transition: transform 0.15s; }
  .big:hover, .big:focus-visible { transform: scale(1.04); outline: none; }
  .big .t { font-size: 18px; }
  .more { display: flex; justify-content: center; margin: 24px 0; }
</style>
