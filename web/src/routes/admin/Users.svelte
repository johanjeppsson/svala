<script lang="ts">
  import Avatar from '../../components/Avatar.svelte';
  import DeviceList from '../../components/DeviceList.svelte';
  import LockEditor from '../../components/LockEditor.svelte';
  import Modal from '../../components/Modal.svelte';
  import { api, client, errorMessage, type S } from '../../lib/api/client';
  import { refreshMe, session } from '../../lib/session.svelte';
  import { toast } from '../../lib/toast.svelte';

  const COLORS = ['#6aa8ff', '#5fd38d', '#f2b84b', '#ff7a7a', '#b48cff', '#4fd1c5', '#f78fb3', '#a3b1c2'];

  let users = $state<S['User'][]>([]);
  let libraries = $state<S['Library'][]>([]);

  // Age limits, as Swedish ratings group them (Btl, 7, 11, 15).
  const AGES = [0, 7, 11, 15];
  const ageLabel = (a: number) => (a === 0 ? 'Only titles for all ages' : `Up to ${a}+`);

  // Dialog state. `editing` is null when creating.
  let open = $state(false);
  let editing = $state<S['User'] | null>(null);
  let name = $state('');
  let role = $state<S['Role']>('member');
  let color = $state(COLORS[0]!);
  let allLibraries = $state(true);
  let libraryIds = $state<number[]>([]);
  // '' is no limit (a select's value is a string).
  let maxAge = $state('');
  let showUnrated = $state(false);
  let autoplayNext = $state(true);
  let changeLock = $state(false);
  let lock = $state<S['LockRequest']>({ kind: 'none' });
  let password = $state('');
  let error = $state('');
  let busy = $state(false);

  async function load() {
    try {
      [users, libraries] = await Promise.all([
        api(() => client.GET('/api/v1/users', { params: { query: { limit: 500 } } })).then((p) => p.items),
        api(() => client.GET('/api/v1/libraries', { params: { query: { limit: 500 } } })).then((p) => p.items),
      ]);
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
  load();

  function openDialog(u: S['User'] | null) {
    editing = u;
    name = u?.name ?? '';
    role = u?.role ?? 'member';
    color = u?.avatar_color ?? COLORS[users.length % COLORS.length]!;
    allLibraries = u?.library_access.all ?? true;
    libraryIds = [...(u?.library_access.library_ids ?? [])];
    maxAge = u?.age_limit.max_age?.toString() ?? '';
    showUnrated = u?.age_limit.show_unrated ?? false;
    autoplayNext = u?.autoplay_next ?? true;
    changeLock = !u;
    lock = { kind: 'none' };
    password = '';
    error = '';
    open = true;
  }

  function toggleLibrary(id: number, on: boolean) {
    libraryIds = on ? [...libraryIds, id] : libraryIds.filter((x) => x !== id);
  }

  async function save(e: SubmitEvent) {
    e.preventDefault();
    busy = true;
    error = '';
    const library_access = { all: allLibraries, library_ids: allLibraries ? [] : libraryIds };
    const age_limit = { max_age: maxAge === '' ? null : Number(maxAge), show_unrated: showUnrated };
    try {
      if (!editing) {
        await api(() =>
          client.POST('/api/v1/users', {
            body: { name, role, avatar_color: color, lock, password: role === 'admin' ? password : null, library_access, age_limit, autoplay_next: autoplayNext },
          }),
        );
        toast(`Added ${name}`);
      } else {
        const id = editing.id;
        const path = { params: { path: { id } } };
        // A password must exist before someone can become an admin.
        if (password) await api(() => client.PUT('/api/v1/users/{id}/password', { ...path, body: { password } }));
        await api(() => client.PATCH('/api/v1/users/{id}', { ...path, body: { name, role, avatar_color: color, library_access, age_limit, autoplay_next: autoplayNext } }));
        if (changeLock) await api(() => client.PUT('/api/v1/users/{id}/lock', { ...path, body: lock }));
        toast(`Saved ${name}`);
        if (id === session.me?.user.id) await refreshMe();
      }
      open = false;
      load();
    } catch (x) {
      error = errorMessage(x);
    } finally {
      busy = false;
    }
  }

  async function remove(u: S['User']) {
    if (!confirm(`Delete the profile "${u.name}"? Their watch progress is deleted too.`)) return;
    try {
      await api(() => client.DELETE('/api/v1/users/{id}', { params: { path: { id: u.id } } }));
      toast(`Deleted ${u.name}`);
      load();
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }

  const libName = (id: number) => libraries.find((l) => l.id === id)?.name ?? `#${id}`;
  const lockLabel = { none: 'No lock', pin: 'PIN', pattern: 'Pattern' } as const;
</script>

<div class="hstack">
  <h2>Profiles</h2>
  <span class="spacer"></span>
  <button onclick={() => openDialog(null)}>+ Add profile</button>
</div>

<table class="list" style="margin-top:16px">
  <thead><tr><th>Profile</th><th>Lock</th><th>Libraries</th><th></th></tr></thead>
  <tbody>
    {#each users as u (u.id)}
      <tr>
        <td class="hstack">
          <Avatar name={u.name} color={u.avatar_color} size={34} />
          <span><b>{u.name}</b>{#if u.role === 'admin'} <span class="badge info">Admin</span>{/if}</span>
        </td>
        <td class="small">{lockLabel[u.lock]}</td>
        <td class="small dim">
          {u.library_access.all ? 'All libraries' : u.library_access.library_ids.map(libName).join(', ') || 'None'}
          {#if u.age_limit.max_age != null}· {ageLabel(u.age_limit.max_age)}{/if}
        </td>
        <td class="hstack" style="justify-content:flex-end">
          <button class="ghost" onclick={() => openDialog(u)}>Edit</button>
          {#if u.id !== session.me?.user.id}<button class="danger" onclick={() => remove(u)}>Delete</button>{/if}
        </td>
      </tr>
    {/each}
  </tbody>
</table>

<Modal {open} title={editing ? `Edit ${editing.name}` : 'Add profile'} onclose={() => (open = false)} width={520}>
  <form class="stack" onsubmit={save}>
    <label class="field">Name <input bind:value={name} required maxlength="40" /></label>

    <div class="field">
      <span class="dim small">Color</span>
      <div class="hstack">
        {#each COLORS as c (c)}
          <button type="button" class="swatch" class:on={c === color} style:background={c} onclick={() => (color = c)}
            aria-label="Color {c}"></button>
        {/each}
      </div>
    </div>

    <label class="field">Role
      <select bind:value={role}>
        <option value="member">Member: watches what their libraries allow</option>
        <option value="admin">Admin: can also manage the server (needs a password)</option>
      </select>
    </label>
    {#if role === 'admin'}
      <label class="field">
        {editing?.has_password ? 'New password (leave empty to keep)' : 'Password (8+ characters)'}
        <input type="password" bind:value={password} minlength="8" autocomplete="new-password"
          required={!editing?.has_password} />
      </label>
    {/if}

    <div class="field">
      <span class="dim small">Libraries</span>
      <label class="check"><input type="checkbox" bind:checked={allLibraries} /> All libraries, including ones added later</label>
      {#if !allLibraries}
        {#each libraries as l (l.id)}
          <label class="check" style="margin-left:24px">
            <input type="checkbox" checked={libraryIds.includes(l.id)} onchange={(e) => toggleLibrary(l.id, e.currentTarget.checked)} />
            {l.name}
          </label>
        {/each}
      {/if}
    </div>

    <div class="field">
      <label class="field">Age limit
        <select bind:value={maxAge}>
          <option value="">None: everything in their libraries</option>
          {#each AGES as a (a)}<option value={a.toString()}>{ageLabel(a)}</option>{/each}
        </select>
      </label>
      {#if maxAge !== ''}
        <label class="check"><input type="checkbox" bind:checked={showUnrated} /> Also titles without an age rating</label>
      {/if}
    </div>

    <label class="check"><input type="checkbox" bind:checked={autoplayNext} /> Play the next episode automatically</label>

    <div class="field">
      <span class="dim small">Sign-in lock</span>
      {#if changeLock}
        <LockEditor bind:value={lock} />
      {:else}
        <div class="hstack">{lockLabel[editing?.lock ?? 'none']} <button type="button" class="link" onclick={() => (changeLock = true)}>Change</button></div>
      {/if}
    </div>

    {#if editing}
      <div class="field">
        Signed-in devices
        {#key editing.id}<DeviceList userId={editing.id} compact />{/key}
      </div>
    {/if}

    <div class="err">{error}</div>
    <div class="hstack">
      <span class="spacer"></span>
      <button class="ghost" type="button" onclick={() => (open = false)}>Cancel</button>
      <button disabled={busy}>{editing ? 'Save' : 'Add profile'}</button>
    </div>
  </form>
</Modal>

<style>
  .swatch { width: 28px; height: 28px; padding: 0; border-radius: 50%; border: 2px solid transparent; }
  .swatch.on { border-color: var(--text); }
</style>
