<script lang="ts">
  import { api, client, errorMessage, type S } from '../../lib/api/client';
  import { ago, fmtTime } from '../../lib/format';
  import { toast } from '../../lib/toast.svelte';
  import Avatar from '../../components/Avatar.svelte';

  let sessions = $state<S['PlaybackSession'][]>([]);
  let status = $state<S['ServerStatus'] | null>(null);
  let logs = $state<S['LogEntry'][]>([]);
  let apps = $state<S['ClientApp'][]>([]);
  // Which apps the server hands out changes only on a deploy: once per visit is enough.
  api(() => client.GET('/api/v1/apps'))
    .then((r) => (apps = r.items))
    .catch(() => {});
  let errorsOnly = $state(false);
  let showAllLogs = $state(false);

  async function load() {
    try {
      [sessions, status, logs] = await Promise.all([
        api(() => client.GET('/api/v1/system/now-playing')).then((r) => r.sessions),
        api(() => client.GET('/api/v1/system/status')),
        api(() =>
          client.GET('/api/v1/system/logs', { params: { query: errorsOnly ? { level: 'error' } : {} } }),
        ).then((r) => r.entries),
      ]);
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
  load();
  $effect(() => {
    const t = setInterval(load, 3000);
    return () => clearInterval(t);
  });

  async function stop(s: S['PlaybackSession']) {
    if (!confirm(`Stop ${s.user_name}'s playback of “${s.title}”?`)) return;
    try {
      await api(() => client.POST('/api/v1/system/now-playing/{id}/stop', { params: { path: { id: s.id } } }));
      toast('Stopped');
      load();
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }

  const MODE: Record<S['PlaybackMode'], { label: string; cls: string }> = {
    direct_play: { label: 'Direct play', cls: 'ok' },
    remux: { label: 'Remux', cls: 'info' },
    audio_transcode: { label: 'Audio transcode', cls: 'warn' },
    full_transcode: { label: 'Transcode', cls: 'bad' },
  };

  const what = (s: S['PlaybackSession']) =>
    s.series_title
      ? `${s.series_title} · ${s.season != null ? `S${s.season}E${s.episode ?? '?'} · ` : ''}${s.title}`
      : s.title;

  function bytes(b: number | null | undefined) {
    if (b == null) return '–';
    const u = ['B', 'KB', 'MB', 'GB', 'TB'];
    let i = 0;
    let v = b;
    while (v >= 1024 && i < u.length - 1) {
      v /= 1024;
      i++;
    }
    return `${v.toFixed(v < 10 && i > 0 ? 1 : 0)} ${u[i]}`;
  }

  function uptime(s: number) {
    const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
    return d ? `${d} d ${h} h` : h ? `${h} h ${m} min` : `${m} min`;
  }

  const time = (t: string) => new Date(t).toLocaleString(undefined, { dateStyle: 'short', timeStyle: 'medium' });
  const visibleLogs = $derived(showAllLogs ? logs : logs.slice(0, 10));
</script>

<h2>Dashboard</h2>

{#if status && status.warnings.length}
  <div class="warnings">
    {#each status.warnings as w (w)}<div class="warning">⚠ {w}</div>{/each}
  </div>
{/if}

<h3 class="section">Now playing</h3>
{#if sessions.length === 0}
  <div class="panel empty-panel dim">Nothing is playing.</div>
{:else}
  <div class="sessions">
    {#each sessions as s (s.id)}
      <div class="panel session" class:idle={!s.playing}>
        <div class="who">
          <Avatar name={s.user_name} color={s.avatar_color} size={36} />
          <div class="grow">
            <div><b>{s.user_name}</b>{#if s.device_name}{' '}<span class="dim">on {s.device_name}</span>{/if}</div>
            <div class="title">{what(s)}</div>
          </div>
          <span class="badge {MODE[s.mode].cls}">{MODE[s.mode].label}</span>
        </div>
        {#if s.duration_seconds}
          <div class="progress">
            <div class="bar"><div style:width="{(100 * (s.position_seconds ?? 0)) / s.duration_seconds}%"></div></div>
            <span class="small dim">{fmtTime(s.position_seconds)} / {fmtTime(s.duration_seconds)}</span>
          </div>
        {/if}
        <div class="small">{s.summary}</div>
        {#if s.reasons.length}
          <ul class="reasons small dim">{#each s.reasons as r (r)}<li>{r}</li>{/each}</ul>
        {/if}
        <div class="foot small dim">
          <span>{s.playing ? 'Playing' : 'Paused or idle'} · started {ago(s.started_at)}</span>
          {#if s.stoppable}<button class="ghost" onclick={() => stop(s)}>Stop</button>{/if}
        </div>
      </div>
    {/each}
  </div>
{/if}

{#if status}
  <h3 class="section">Server</h3>
  <div class="stats">
    <div class="panel stat">
      <div class="dim small">Transcodes</div>
      <div class="big">{status.streams.transcodes_active} <span class="dim">/ {status.streams.transcodes_max}</span></div>
      <div class="dim small">Remux {status.streams.remux_active} / {status.streams.remux_max} · <a href="/admin/settings">limits</a></div>
    </div>
    <div class="panel stat">
      <div class="dim small">CPU load</div>
      <div class="big">{status.load_average ? status.load_average[0]?.toFixed(2) : '–'} <span class="dim">/ {status.cpu_count} cores</span></div>
      <div class="dim small">{status.load_average ? `5 min ${status.load_average[1]?.toFixed(2)} · 15 min ${status.load_average[2]?.toFixed(2)}` : ''}</div>
    </div>
    <div class="panel stat">
      <div class="dim small">Up for</div>
      <div class="big">{uptime(status.uptime_seconds)}</div>
      <div class="dim small">Svala {status.version} · ffmpeg {status.ffmpeg_version ?? 'missing'}</div>
    </div>
    <div class="panel stat">
      <div class="dim small">Last database backup</div>
      <div class="big">{status.backups?.last_at ? ago(status.backups.last_at) : 'None yet'}</div>
      <div class="dim small" title={status.backups?.dir}>
        {status.backups ? `${status.backups.count} kept · ${bytes(status.backups.last_bytes)} · daily` : 'Backups are off'}
      </div>
    </div>
    <div class="panel stat">
      <div class="dim small">Android apps</div>
      <div class="big">{apps.length ? apps.map((a) => a.version_name).filter((v, i, all) => all.indexOf(v) === i).join(' · ') : 'None'}</div>
      <div class="dim small">
        {#each apps as a, i (a.platform)}{#if i}{' · '}{/if}<a href={a.download_url} download>{a.platform === 'tv' ? 'TV' : 'Phone'} ({bytes(a.size_bytes)})</a>{:else}Not published on this server{/each}
      </div>
    </div>
    <div class="panel stat">
      <div class="dim small">Storage used by Svala</div>
      <div class="big">{bytes(status.database_bytes + status.cache_bytes)}</div>
      <div class="dim small">Database {bytes(status.database_bytes)} · cache {bytes(status.cache_bytes)} · memory {bytes(status.memory_bytes)}</div>
    </div>
  </div>

  <table class="list disks">
    <thead><tr><th>Disk</th><th>Free</th><th style="width:40%"></th></tr></thead>
    <tbody>
      {#each status.disks as d (d.path)}
        <tr class:low={d.low}>
          <td>{d.label}<div class="dim small">{d.path}</div></td>
          <td class="small">{bytes(d.free_bytes)} of {bytes(d.total_bytes)}</td>
          <td><div class="bar"><div style:width="{100 - (100 * d.free_bytes) / Math.max(1, d.total_bytes)}%"></div></div></td>
        </tr>
      {/each}
    </tbody>
  </table>
{/if}

<h3 class="section logs-head">
  Recent warnings and errors
  <label class="small check-inline"><input type="checkbox" bind:checked={errorsOnly} onchange={load} /> Errors only</label>
</h3>
{#if logs.length === 0}
  <div class="panel empty-panel dim">Nothing logged since the server started.</div>
{:else}
  <div class="panel logs">
    {#each visibleLogs as e, i (i)}
      <div class="log">
        <span class="badge {e.level === 'error' ? 'bad' : 'warn'}">{e.level}</span>
        <span class="small dim t">{time(e.time)}</span>
        <span class="msg">{e.message}<span class="dim small"> · {e.source.replace(/^svala_server::/, '')}</span></span>
      </div>
    {/each}
    {#if logs.length > 10}
      <button class="link small" onclick={() => (showAllLogs = !showAllLogs)}>
        {showAllLogs ? 'Show fewer' : `Show all ${logs.length}`}
      </button>
    {/if}
  </div>
{/if}

<style>
  .warnings { display: flex; flex-direction: column; gap: 8px; margin: 12px 0; }
  .warning { background: #3a2f15; border: 1px solid #5c4a1f; color: var(--warn); border-radius: 9px; padding: 10px 14px; }
  .empty-panel { padding: 14px 18px; }
  .sessions { display: grid; grid-template-columns: repeat(auto-fill, minmax(340px, 1fr)); gap: 14px; }
  .session { display: flex; flex-direction: column; gap: 8px; }
  .session.idle { opacity: 0.65; }
  .who { display: flex; gap: 12px; align-items: center; }
  .grow { flex: 1; min-width: 0; }
  .title { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .progress { display: flex; align-items: center; gap: 10px; }
  .progress .bar { flex: 1; }
  .reasons { margin: 0; padding-left: 18px; }
  .foot { display: flex; justify-content: space-between; align-items: center; }
  .stats { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 14px; }
  .stat { display: flex; flex-direction: column; gap: 4px; }
  .big { font-size: 24px; font-weight: 650; }
  .disks { margin-top: 14px; }
  .disks tr.low td:first-child { color: var(--warn); }
  .disks tr.low .bar > div { background: var(--warn); }
  .logs-head { display: flex; justify-content: space-between; align-items: center; }
  .check-inline { text-transform: none; letter-spacing: 0; display: flex; gap: 6px; align-items: center; font-weight: 400; }
  .check-inline input { width: auto; }
  .logs { display: flex; flex-direction: column; gap: 8px; padding: 12px 16px; }
  .log { display: grid; grid-template-columns: 64px 160px 1fr; gap: 10px; align-items: baseline; }
  .msg { word-break: break-word; }
</style>
