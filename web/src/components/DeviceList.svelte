<script lang="ts">
  // Signed-in devices: your own (no `userId`) or, for admins, someone else's. Buttons are
  // type="button" because this is also shown inside the profile form.
  import { api, client, errorMessage, type S } from '../lib/api/client';
  import { ago } from '../lib/format';
  import { signOut } from '../lib/session.svelte';
  import { toast } from '../lib/toast.svelte';

  let { userId, compact = false }: { userId?: number; compact?: boolean } = $props();

  let devices = $state<S['Device'][] | null>(null);
  let renaming = $state<number | null>(null);
  let newName = $state('');

  async function load() {
    try {
      devices = (
        userId == null
          ? await api(() => client.GET('/api/v1/me/devices'))
          : await api(() => client.GET('/api/v1/users/{id}/devices', { params: { path: { id: userId } } }))
      ).items;
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
  load();

  const label = (d: S['Device']) => d.device_name ?? d.client ?? 'Unknown device';

  async function remove(d: S['Device']) {
    if (d.current && userId == null) {
      if (confirm('Sign out on this device?')) await signOut();
      return;
    }
    try {
      if (userId == null)
        await api(() => client.DELETE('/api/v1/me/devices/{id}', { params: { path: { id: d.id } } }));
      else
        await api(() =>
          client.DELETE('/api/v1/users/{id}/devices/{device_id}', { params: { path: { id: userId, device_id: d.id } } }),
        );
      toast(`Signed out: ${label(d)}`);
      load();
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }

  async function removeAll() {
    const others = devices?.filter((d) => !d.current) ?? [];
    if (!others.length || !confirm(`Sign out on ${others.length} other device${others.length === 1 ? '' : 's'}?`)) return;
    try {
      if (userId == null) {
        for (const d of others)
          await api(() => client.DELETE('/api/v1/me/devices/{id}', { params: { path: { id: d.id } } }));
      } else {
        await api(() => client.DELETE('/api/v1/users/{id}/devices', { params: { path: { id: userId } } }));
      }
      toast('Signed out everywhere else');
      load();
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }

  async function rename(d: S['Device']) {
    try {
      await api(() =>
        client.PATCH('/api/v1/me/devices/{id}', { params: { path: { id: d.id } }, body: { device_name: newName } }),
      );
      renaming = null;
      load();
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
</script>

{#if devices === null}
  <div class="dim small">Loading…</div>
{:else if devices.length === 0}
  <div class="dim small">Not signed in anywhere.</div>
{:else}
  <div class="devices" class:compact>
    {#each devices as d (d.id)}
      <div class="device">
        <div class="grow">
          {#if renaming === d.id}
            <form
              class="hstack"
              onsubmit={(e) => {
                e.preventDefault();
                rename(d);
              }}
            >
              <input bind:value={newName} maxlength="60" placeholder="e.g. Living room TV" aria-label="Device name" />
              <button>Save</button>
              <button type="button" class="ghost" onclick={() => (renaming = null)}>Cancel</button>
            </form>
          {:else}
            <div>
              <b>{label(d)}</b>
              {#if d.current}<span class="badge ok">This device</span>{/if}
              {#if d.admin_unlocked}<span class="badge warn">Admin unlocked</span>{/if}
            </div>
            <div class="dim small">
              {#if d.device_name && d.client}{d.client} ·{/if}
              {#if d.now_playing}<span class="playing">▶ {d.now_playing}</span> ·{/if}
              used {ago(d.last_seen_at)} · signed in {ago(d.signed_in_at)}
            </div>
          {/if}
        </div>
        {#if renaming !== d.id}
          {#if userId == null}
            <button
              type="button"
              class="ghost"
              onclick={() => {
                renaming = d.id;
                newName = d.device_name ?? '';
              }}>Rename</button
            >
          {/if}
          {#if !(d.current && userId != null)}
            <button type="button" class="ghost" onclick={() => remove(d)}>Sign out</button>
          {/if}
        {/if}
      </div>
    {/each}
  </div>
  {#if devices.some((d) => !d.current)}
    <button type="button" class="link small all" onclick={removeAll}>Sign out on all {userId == null ? 'other ' : ''}devices</button>
  {/if}
{/if}

<style>
  .devices { display: flex; flex-direction: column; border: 1px solid var(--line); border-radius: var(--radius); background: var(--panel); }
  .device { display: flex; gap: 10px; align-items: center; padding: 12px 16px; }
  .device + .device { border-top: 1px solid var(--line); }
  .compact .device { padding: 8px 12px; }
  .grow { flex: 1; min-width: 0; }
  .grow > div { overflow: hidden; text-overflow: ellipsis; }
  .playing { color: var(--ok); }
  .badge { margin-left: 6px; }
  .all { margin-top: 10px; }
</style>
