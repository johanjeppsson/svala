<script lang="ts">
  import Modal from '../../components/Modal.svelte';
  import FolderPicker from '../../components/FolderPicker.svelte';
  import { api, client, errorMessage, type S } from '../../lib/api/client';
  import { ago } from '../../lib/format';
  import { toast } from '../../lib/toast.svelte';

  let libraries = $state<S['Library'][]>([]);
  let jobs = $state<Record<number, S['Job']>>({});
  let adding = $state(false);
  let path = $state('/');
  let kind = $state<S['LibraryKind']>('tv');
  let name = $state('');
  let error = $state('');

  async function load() {
    try {
      libraries = (await api(() => client.GET('/api/v1/libraries', { params: { query: { limit: 500 } } }))).items;
      for (const l of libraries) {
        if (l.active_scan_job_id)
          jobs[l.id] = await api(() => client.GET('/api/v1/system/jobs/{id}', { params: { path: { id: l.active_scan_job_id! } } }));
      }
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
  load();
  // Live progress while scans run.
  $effect(() => {
    if (!libraries.some((l) => l.active_scan_job_id)) return;
    const t = setInterval(load, 1500);
    return () => clearInterval(t);
  });

  async function add(e: SubmitEvent) {
    e.preventDefault();
    try {
      const lib = await api(() => client.POST('/api/v1/libraries', { body: { path, kind, name: name.trim() || null } }));
      toast(`Added ${lib.name}. Scanning…`);
      adding = false;
      load();
    } catch (x) {
      error = errorMessage(x);
    }
  }

  async function scan(l: S['Library']) {
    try {
      await api(() => client.POST('/api/v1/libraries/{id}/scans', { params: { path: { id: l.id } } }));
      load();
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }

  async function remove(l: S['Library']) {
    if (!confirm(`Remove "${l.name}" from Svala? Its ${l.item_count} items and everyone's watch progress for them are removed. Files on disk are not touched.`)) return;
    try {
      await api(() => client.DELETE('/api/v1/libraries/{id}', { params: { path: { id: l.id } } }));
      toast(`Removed ${l.name}`);
      load();
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
</script>

<div class="hstack">
  <h2>Libraries</h2>
  <span class="spacer"></span>
  <button onclick={() => { adding = true; error = ''; name = ''; }}>+ Add library</button>
</div>

<table class="list" style="margin-top:16px">
  <thead><tr><th>Name</th><th>Folder</th><th>Items</th><th>Last scan</th><th></th></tr></thead>
  <tbody>
    {#each libraries as l (l.id)}
      {@const job = l.active_scan_job_id ? jobs[l.id] : null}
      <tr>
        <td><b>{l.name}</b> <span class="badge">{l.kind === 'tv' ? 'TV' : 'Movies'}</span></td>
        <td class="dim small">{l.path}</td>
        <td>{l.item_count}</td>
        <td class="small">
          {#if job}
            <span class="badge info">{job.state === 'queued' ? 'Queued' : 'Scanning'}</span>
            {#if job.progress_total}{job.progress_done}/{job.progress_total}{/if}
          {:else}{ago(l.last_scanned_at)}{/if}
        </td>
        <td class="hstack">
          <button class="ghost" disabled={!!job} onclick={() => scan(l)}>Scan now</button>
          <button class="danger" onclick={() => remove(l)}>Remove</button>
        </td>
      </tr>
    {:else}
      <tr><td colspan="5"><div class="empty">No libraries yet. Add a folder to get started.</div></td></tr>
    {/each}
  </tbody>
</table>

<Modal open={adding} title="Add library" onclose={() => (adding = false)} width={560}>
  <form class="stack" onsubmit={add}>
    <div class="field small dim">Folder on the server</div>
    <FolderPicker bind:value={path} />
    <div class="small">Selected: <b>{path}</b></div>
    <label class="field">Kind
      <select bind:value={kind}>
        <option value="tv">TV shows (one folder per show)</option>
        <option value="movies">Movies</option>
      </select>
    </label>
    <label class="field">Name (optional, defaults to the folder name)<input bind:value={name} maxlength="60" /></label>
    <div class="err">{error}</div>
    <div class="hstack"><span class="spacer"></span>
      <button class="ghost" type="button" onclick={() => (adding = false)}>Cancel</button>
      <button>Add and scan</button></div>
  </form>
</Modal>
