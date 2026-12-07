<script lang="ts">
  import Modal from '../../components/Modal.svelte';
  import FolderPicker from '../../components/FolderPicker.svelte';
  import LanguageSelect from '../../components/LanguageSelect.svelte';
  import { api, client, errorMessage, type S } from '../../lib/api/client';
  import { ago } from '../../lib/format';
  import { toast } from '../../lib/toast.svelte';
  import { loadLibraries } from '../../lib/libraries.svelte';

  let libraries = $state<S['Library'][]>([]);
  let jobs = $state<Record<number, S['Job']>>({});
  let adding = $state(false);
  let path = $state('/');
  let kind = $state<S['LibraryKind']>('tv');
  let name = $state('');
  let language = $state('');
  let error = $state('');
  let editing = $state<S['Library'] | null>(null);
  let editName = $state('');
  let editLanguage = $state('');
  let editKind = $state<S['LibraryKind']>('tv');
  let editError = $state('');

  const KIND: Record<S['LibraryKind'], string> = { tv: 'TV', movies: 'Movies', mixed: 'Mixed' };

  async function load() {
    try {
      libraries = (await api(() => client.GET('/api/v1/libraries', { params: { query: { limit: 500 } } }))).items;
      loadLibraries();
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
      const lib = await api(() => client.POST('/api/v1/libraries', {
          body: { path, kind, name: name.trim() || null, metadata_language: language.trim() || null },
        }));
      toast(`Added ${lib.name}. Scanning…`);
      adding = false;
      load();
    } catch (x) {
      error = errorMessage(x);
    }
  }

  function edit(l: S['Library']) {
    editing = l;
    editName = l.name;
    editLanguage = l.metadata_language ?? '';
    editKind = l.kind;
    editError = '';
  }

  async function saveEdit(e: SubmitEvent) {
    e.preventDefault();
    const l = editing!;
    const lang = editLanguage.trim() || null;
    try {
      await api(() =>
        client.PATCH('/api/v1/libraries/{id}', {
          params: { path: { id: l.id } },
          body: {
            ...(editName.trim() !== l.name ? { name: editName.trim() } : {}),
            ...(editKind !== l.kind ? { kind: editKind } : {}),
            ...(lang !== (l.metadata_language ?? null) ? { metadata_language: lang } : {}),
          },
        }),
      );
      toast(
        editKind !== l.kind
          ? `Saved. Rescanning ${l.name}…`
          : lang !== (l.metadata_language ?? null)
            ? `Saved. Fetching ${l.name}'s metadata again…`
            : 'Saved',
      );
      editing = null;
      load();
    } catch (x) {
      editError = errorMessage(x);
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
        <td><b>{l.name}</b> <span class="badge">{KIND[l.kind]}</span>
          {#if l.metadata_language}<span class="badge">{l.metadata_language}</span>{/if}</td>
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
          <button class="ghost" onclick={() => edit(l)}>Edit</button>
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
        <option value="mixed">Mixed: series and movies together</option>
      </select>
    </label>
    <label class="field">Name (optional, defaults to the folder name)<input bind:value={name} maxlength="60" /></label>
    <label class="field">Metadata language
      <LanguageSelect bind:value={language} defaultLabel="Server default (Settings)" />
      <span class="dim small">For a folder named in another language, e.g. Swedish for Swedish titles.</span>
    </label>
    <div class="err">{error}</div>
    <div class="hstack"><span class="spacer"></span>
      <button class="ghost" type="button" onclick={() => (adding = false)}>Cancel</button>
      <button>Add and scan</button></div>
  </form>
</Modal>

<Modal open={!!editing} title="Edit library" onclose={() => (editing = null)} width={480}>
  <form class="stack" onsubmit={saveEdit}>
    <label class="field">Name<input bind:value={editName} maxlength="60" /></label>
    <label class="field">Kind
      <select bind:value={editKind}>
        <option value="tv">TV shows (one folder per show)</option>
        <option value="movies">Movies</option>
        <option value="mixed">Mixed: series and movies together</option>
      </select>
      {#if editing && editKind !== editing.kind}
        <span class="dim small">Saving rescans the library to sort its videos again. Files aren't analysed again, and watch
          progress is kept; videos that change between series and movie are identified again.</span>
      {/if}
    </label>
    <label class="field">Metadata language
      <LanguageSelect bind:value={editLanguage} defaultLabel="Server default (Settings)" />
      <span class="dim small">
        Language of titles and plots from TMDB, and of the names searched for. Leave empty to use the server default
        (Settings). Changing it fetches this library's metadata again.
      </span>
    </label>
    <div class="err">{editError}</div>
    <div class="hstack"><span class="spacer"></span>
      <button class="ghost" type="button" onclick={() => (editing = null)}>Cancel</button>
      <button>Save</button></div>
  </form>
</Modal>
