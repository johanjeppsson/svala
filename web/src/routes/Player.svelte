<script lang="ts">
  import { sized } from '../lib/images';
  import { onDestroy } from 'svelte';
  import { api, client, errorMessage, type S } from '../lib/api/client';
  import { CAPS } from '../lib/caps';
  import { epCode, episodeName, fmtTime, genresAndRating, videoLabel } from '../lib/format';
  import IdentifyDialog from '../components/IdentifyDialog.svelte';
  import { isAdmin, session } from '../lib/session.svelte';
  import { navigate } from '../lib/router.svelte';

  let { id }: { id: number } = $props();

  let item = $state<S['Item'] | null>(null);
  let plan = $state<S['PlaybackPlan'] | null>(null);
  let error = $state('');
  let video = $state<HTMLVideoElement>();
  /** Stream start within the item, for streams restarted at a position (seek_method = restart). */
  let offset = $state(0);
  let currentTime = $state(0);
  let scrubbing = $state(false);
  let subId = $state('');
  let subStatus = $state('');
  let resumedAt = $state(0);
  let started = false;
  let identifying = $state(false);
  let lastReport = 0;

  const position = () => offset + (video?.currentTime ?? 0);

  // ---- Up next: when an episode ends, offer the next one and, if the profile wants it, play it
  // after a countdown.
  const UP_NEXT_SECONDS = 10;
  let upNext = $state<S['NextEpisode'] | null>(null);
  let countdown = $state<number | null>(null);
  let ticker: ReturnType<typeof setInterval> | undefined;
  function offerNext(n: S['NextEpisode']) {
    upNext = n;
    if (session.me?.user.autoplay_next === false) return;
    countdown = UP_NEXT_SECONDS;
    ticker = setInterval(() => {
      if (countdown !== null && --countdown <= 0) playNext();
    }, 1000);
  }
  function cancelNext() {
    clearInterval(ticker);
    countdown = null;
  }
  function playNext() {
    cancelNext();
    if (upNext) navigate(`/play/${upNext.id}`, true);
  }
  onDestroy(cancelNext);

  // ---- Progress reporting: every 10 s while playing, on pause/end, and when leaving. Only once
  // playback has really started, so opening and backing out doesn't clobber the resume point.
  function report(force = false, at?: number) {
    if (!started || (!force && Date.now() - lastReport < 10_000)) return;
    lastReport = Date.now();
    fetch(`/api/v1/me/items/${id}/progress`, {
      method: 'PUT',
      keepalive: true,
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ position_seconds: at ?? position() }),
    }).catch(() => {});
  }
  const onPageHide = () => report(true);
  addEventListener('pagehide', onPageHide);
  onDestroy(() => {
    report(true);
    removeEventListener('pagehide', onPageHide);
  });

  async function load(audioStreamIndex: number | null, startAt: number | null) {
    try {
      const [it, p] = await Promise.all([
        item ?? api(() => client.GET('/api/v1/items/{id}', { params: { path: { id } } })),
        api(() =>
          client.POST('/api/v1/items/{id}/playback-plan', {
            params: { path: { id } },
            body: { capabilities: CAPS, audio_stream_index: audioStreamIndex },
          }),
        ),
      ]);
      item = it;
      plan = p;
      const resume = startAt ?? it.user_data.position_seconds;
      if (startAt == null) resumedAt = resume;
      // Wait for the <video> to render.
      queueMicrotask(() => loadAt(resume));
    } catch (x) {
      error = errorMessage(x);
    }
  }
  load(null, null);

  function loadAt(t: number) {
    if (!video || !plan) return;
    started = false;
    currentTime = t;
    if (plan.seek_method === 'restart') {
      offset = t;
      video.src = `${plan.url}&start_seconds=${t.toFixed(1)}`;
    } else {
      offset = 0;
      if (!video.src.endsWith(plan.url)) video.src = plan.url;
      video.currentTime = t;
    }
    video.play().catch(() => {});
    shiftCues();
    setSubs(subId);
  }

  // Subtitles are timed from the start of the file; shift them when a stream starts at an offset.
  function shiftCues() {
    const cues = video?.querySelector('track')?.track.cues;
    if (!cues) return;
    for (const c of Array.from(cues) as (TextTrackCue & { _s?: number; _e?: number })[]) {
      if (c._s === undefined) [c._s, c._e] = [c.startTime, c.endTime];
      c.startTime = Math.max(0, c._s - offset);
      c.endTime = Math.max(0, c._e! - offset);
    }
  }

  function setSubs(sid: string) {
    if (!video || !plan) return;
    subId = sid;
    video.querySelectorAll('track').forEach((t) => t.remove());
    subStatus = '';
    const s = plan.subtitles.find((x) => x.id === sid);
    if (!s?.url) return;
    if (s.source === 'embedded' && !plan.subtitles_ready) subStatus = 'Extracting subtitles from the file… (first time only, can take ~30 s)';
    const t = document.createElement('track');
    Object.assign(t, { kind: 'subtitles', label: s.label, srclang: s.language ?? 'und', src: s.url, default: true });
    t.addEventListener('load', () => {
      subStatus = '';
      if (plan) plan.subtitles_ready = true;
      t.track.mode = 'showing';
      shiftCues();
    });
    t.addEventListener('error', () => (subStatus = 'Could not load these subtitles.'));
    video.appendChild(t);
    t.track.mode = 'showing';
  }

  const MODE_BADGE: Record<string, string> = { direct_play: 'ok', remux: 'info', audio_transcode: 'warn', full_transcode: 'bad' };
  const MODE_LABEL: Record<string, string> = {
    direct_play: 'Direct play',
    remux: 'Remux',
    audio_transcode: 'Audio transcode',
    full_transcode: 'Full transcode',
  };
  const unavailable = $derived(plan?.subtitles.find((s) => s.unavailable_reason));
</script>

<div class="page">
  <button class="link small" onclick={() => history.back()}>← Back</button>
  {#if error}<div class="empty">{error}</div>{/if}
  {#if plan && item}
    <div class="player">
      <div>
        <!-- svelte-ignore a11y_media_has_caption -->
        <video
          bind:this={video}
          controls
          playsinline
          poster={sized(item.images.thumb ?? item.images.backdrop ?? item.series_images?.backdrop, 1280)}
          ontimeupdate={() => {
            if (!scrubbing) currentTime = position();
            if (!video!.paused) report();
          }}
          onplaying={() => (started = true)}
          onpause={() => {
            if (!video!.ended) report(true);
          }}
          onended={() => {
            report(true, plan?.duration_seconds ?? position());
            // A film split over several files plays on into the next part.
            if (item?.next_part_id) navigate(`/play/${item.next_part_id}`, true);
            else if (item?.next_episode) offerNext(item.next_episode);
          }}
          onplay={() => {
            // Watching on (e.g. rewinding to the credits) puts the offer away.
            cancelNext();
            upNext = null;
          }}
        ></video>
        {#if upNext}
          <div class="upnext" role="dialog" aria-label="Up next">
            {#if upNext.images.thumb}<img src={sized(upNext.images.thumb, 400)} alt="" />{/if}
            <div class="stack">
              <div class="dim small">{countdown !== null ? `Up next in ${countdown} s` : 'Up next'}</div>
              <b>{[epCode(upNext), episodeName(upNext)].filter(Boolean).join(' · ')}</b>
              <div class="row">
                <button onclick={playNext}>Play now</button>
                {#if countdown !== null}<button class="ghost" onclick={cancelNext}>Cancel</button>{/if}
              </div>
            </div>
          </div>
        {/if}
        {#if plan.seek_method === 'restart'}
          <div class="scrub">
            <span>{fmtTime(currentTime)}</span>
            <input
              type="range"
              min="0"
              max={Math.floor(plan.duration_seconds ?? 0)}
              step="1"
              value={currentTime}
              oninput={(e) => {
                scrubbing = true;
                currentTime = +e.currentTarget.value;
              }}
              onchange={(e) => {
                scrubbing = false;
                loadAt(+e.currentTarget.value);
              }}
              aria-label="Seek"
            />
            <span>{fmtTime(plan.duration_seconds)}</span>
          </div>
        {/if}
        <h2 class="title">
          {#if item.series_title}<a href="/series/{item.series_id}">{item.series_title}</a> · {epCode(item)}{#if episodeName(item)}{' · '}{episodeName(item)}{/if}{:else}{item.title}{#if item.part}<span class="dim"> · Part {item.part}</span>{/if}{/if}
          {#if item.kind === 'movie' && isAdmin()}
            <button class="ghost small" type="button" onclick={() => (identifying = true)}>Identify…</button>
          {/if}
        </h2>
        {#if item.kind === 'movie' && (item.year || genresAndRating(item))}
          <div class="dim">{[item.year, genresAndRating(item)].filter(Boolean).join(' · ')}</div>
        {/if}
        {#if item.overview}<p class="dim">{item.overview}</p>{/if}
      </div>

      <aside class="panel stack">
        {#if resumedAt > 0}
          <div class="small dim">
            Resumed at {fmtTime(resumedAt)} ·
            <button
              class="link small"
              onclick={() => {
                resumedAt = 0;
                loadAt(0);
              }}>Start over</button
            >
          </div>
        {/if}
        <div>
          <span class="badge {MODE_BADGE[plan.mode]}">{MODE_LABEL[plan.mode] ?? plan.mode}</span>
          <ul class="reasons">
            {#each plan.reasons as r, i (i)}<li>{r}</li>{/each}
          </ul>
        </div>
        {#if item.versions.length > 1}
          <label class="field"
            >Version
            <select onchange={(e) => navigate(`/play/${e.currentTarget.value}`, true)}>
              {#each item.versions as v (v.id)}<option value={v.id} selected={v.id === item.id} title={v.file_name}>{v.label}</option>{/each}
            </select>
          </label>
        {/if}
        <label class="field"
          >Audio
          <select
            onchange={(e) => {
              plan = null;
              load(+e.currentTarget.value, position());
            }}
          >
            {#each plan.audio_streams as a (a.index)}<option value={a.index} selected={a.selected}>{a.label}</option>{/each}
          </select>
        </label>
        <label class="field"
          >Subtitles
          <select value={subId} onchange={(e) => setSubs(e.currentTarget.value)}>
            <option value="">Off</option>
            {#each plan.subtitles as s (s.id)}<option value={s.id} disabled={!s.url}>{s.label}</option>{/each}
          </select>
        </label>
        {#if subStatus}<div class="note">{subStatus}</div>{/if}
        {#if unavailable}<div class="note">{unavailable.unavailable_reason}</div>{/if}
        <div class="dim small">
          <div><b>Client:</b> {CAPS.name}: {CAPS.video_codecs.join(', ')} · {CAPS.audio_codecs.join(', ')}</div>
          <div><b>File:</b> {item.file_name}{item.video ? ` · ${videoLabel(item.video)}` : ''}</div>
        </div>
      </aside>
    </div>
  {/if}
</div>

{#if item && item.kind === 'movie' && isAdmin()}
  <IdentifyDialog
    kind="movie"
    id={item.id}
    title={item.title}
    open={identifying}
    onclose={() => (identifying = false)}
    onchange={async () => {
      // New title and plot; playback continues undisturbed.
      item = await api(() => client.GET('/api/v1/items/{id}', { params: { path: { id } } }));
    }}
  />
{/if}

<style>
  .player { display: grid; grid-template-columns: minmax(0, 1fr) 340px; gap: 22px; margin-top: 12px; }
  @media (max-width: 1000px) { .player { grid-template-columns: 1fr; } }
  .upnext { display: flex; gap: 14px; align-items: center; margin-top: 10px; padding: 12px; background: var(--panel); border: 1px solid var(--line); border-radius: var(--radius); }
  .upnext img { width: 160px; aspect-ratio: 16 / 9; object-fit: cover; border-radius: 6px; }
  .upnext .row { display: flex; gap: 8px; margin-top: 6px; }
  video { width: 100%; background: #000; border-radius: var(--radius); max-height: 74vh; }
  .scrub { display: flex; gap: 12px; align-items: center; color: var(--dim); font-size: 13px; font-variant-numeric: tabular-nums; margin-top: 8px; }
  .scrub input { flex: 1; accent-color: var(--accent); }
  .title { font-size: 22px; margin-top: 16px; }
  .title a { color: var(--text); }
  .reasons { margin: 10px 0 0; padding-left: 18px; color: var(--dim); font-size: 13px; }
  .reasons li { margin: 4px 0; }
  .note { color: var(--warn); font-size: 13px; }
</style>
