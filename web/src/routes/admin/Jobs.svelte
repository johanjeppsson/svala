<script lang="ts">
  import { api, client, errorMessage, type S } from '../../lib/api/client';
  import { ago } from '../../lib/format';
  import { toast } from '../../lib/toast.svelte';

  let jobs = $state<S['Job'][]>([]);
  let tasks = $state<S['BackgroundTasks'] | null>(null);

  async function load() {
    try {
      [jobs, tasks] = await Promise.all([
        api(() => client.GET('/api/v1/system/jobs', { params: { query: { limit: 50 } } })).then((p) => p.items),
        api(() => client.GET('/api/v1/system/background-tasks')),
      ]);
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
  load();
  $effect(() => {
    const t = setInterval(load, 2000);
    return () => clearInterval(t);
  });

  async function cancel(j: S['Job']) {
    try {
      await api(() => client.POST('/api/v1/system/jobs/{id}/cancel', { params: { path: { id: j.id } } }));
      load();
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }

  const BADGE: Record<string, string> = { queued: '', running: 'info', succeeded: 'ok', failed: 'bad', cancelled: 'warn' };
  const TRIGGER: Record<string, string> = { manual: 'manual', scheduled: 'scheduled', library_added: 'new library', after_scan: 'after a scan' };
  const pct = (j: S['Job']) => (j.progress_total ? (100 * j.progress_done) / j.progress_total : 0);
</script>

<h2>Jobs</h2>

{#if tasks}
  <div class="tasks">
    <div class="panel">
      <div class="dim small">Subtitle extraction</div>
      {#if !tasks.subtitle_extraction.enabled}
        <div>Off</div>
      {:else if tasks.subtitle_extraction.total === 0}
        <div>All extracted</div>
      {:else}
        <div>
          {tasks.subtitle_extraction.done} of {tasks.subtitle_extraction.total} files{tasks.subtitle_extraction.failed
            ? ` (${tasks.subtitle_extraction.failed} failed)`
            : ''}
        </div>
        <div class="dim small">
          {tasks.subtitle_extraction.paused ? 'Paused while something is playing' : (tasks.subtitle_extraction.current ?? '')}
        </div>
        <div class="bar"><div style:width="{(100 * tasks.subtitle_extraction.done) / tasks.subtitle_extraction.total}%"></div></div>
      {/if}
    </div>
    <div class="panel">
      <div class="dim small">Artwork</div>
      {#if tasks.artwork.total === 0}
        <div>All sizes ready</div>
      {:else}
        <div>Preparing {tasks.artwork.done} of {tasks.artwork.total} images</div>
        <div class="dim small">{tasks.artwork.paused ? 'Paused while something is playing' : 'Resized copies for faster browsing'}</div>
        <div class="bar"><div style:width="{(100 * tasks.artwork.done) / tasks.artwork.total}%"></div></div>
      {/if}
    </div>
    <div class="panel">
      <div class="dim small">Automatic rescans</div>
      {#if tasks.scheduled_scans.enabled}
        <div>Every {tasks.scheduled_scans.interval_minutes} min</div>
        {#if tasks.scheduled_scans.next_run_at}<div class="dim small">Next {ago(tasks.scheduled_scans.next_run_at)}</div>{/if}
      {:else}
        <div>Off</div>
      {/if}
    </div>
  </div>
{/if}

<h3 class="section">Recent jobs</h3>
<table class="list">
  <thead><tr><th>Job</th><th>State</th><th>Progress</th><th>Started</th><th></th></tr></thead>
  <tbody>
    {#each jobs as j (j.id)}
      <tr>
        <td>
          {j.kind === 'identify' ? 'Identify' : 'Scan'} <b>{j.library_name ?? '(removed library)'}</b>
          <div class="dim small">{TRIGGER[j.trigger] ?? j.trigger}</div>
        </td>
        <td>
          <span class="badge {BADGE[j.state]}">{j.state}</span>
          {#if j.error}<div class="err">{j.error}</div>{/if}
        </td>
        <td class="small" style="min-width:220px">
          {#if j.state === 'running'}
            {#if j.progress_total != null}
              {j.progress_done} / {j.progress_total} {j.kind === 'identify' ? 'series or movies' : 'new or changed files'}
              <div class="bar"><div style:width="{pct(j)}%"></div></div>
            {:else}Listing files…{/if}
            {#if j.current}<div class="dim">{j.current}</div>{/if}
          {:else if j.identify_result}
            {@const r = j.identify_result}
            {[
              r.matched && `${r.matched} matched`,
              r.updated && `${r.updated} updated`,
              r.review && `${r.review} to review`,
              r.not_found && `${r.not_found} not found`,
              r.failed && `${r.failed} failed`,
            ]
              .filter(Boolean)
              .join(' · ') || 'Nothing new'}
            {#if r.review}<a href="/admin/identification">Review</a>{/if}
          {:else if j.scan_result}
            {j.scan_result.files} files · {j.scan_result.probed} analysed · {j.scan_result.removed} removed{j.scan_result.errors
              ? ` · ${j.scan_result.errors} errors`
              : ''}
          {/if}
        </td>
        <td class="small dim">{ago(j.started_at ?? j.created_at)}</td>
        <td>{#if j.state === 'queued' || j.state === 'running'}<button class="ghost" onclick={() => cancel(j)}>Cancel</button>{/if}</td>
      </tr>
    {:else}
      <tr><td colspan="5"><div class="empty">No jobs yet.</div></td></tr>
    {/each}
  </tbody>
</table>

<style>
  .tasks { display: grid; grid-template-columns: repeat(auto-fit, minmax(260px, 1fr)); gap: 14px; margin-top: 16px; }
  .tasks .panel { display: flex; flex-direction: column; gap: 4px; }
</style>
