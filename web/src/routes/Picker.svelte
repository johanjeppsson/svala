<script lang="ts">
  import Avatar from '../components/Avatar.svelte';
  import LockPad from '../components/LockPad.svelte';
  import { api, client, errorMessage, type S } from '../lib/api/client';
  import { refreshMe } from '../lib/session.svelte';

  let profiles = $state<S['Profile'][]>([]);
  let chosen = $state<S['Profile'] | null>(null);
  let usePassword = $state(false);
  let password = $state('');
  let remember = $state(false);
  let error = $state('');
  let pad = $state<LockPad>();

  api(() => client.GET('/api/v1/auth/profiles', { params: { query: { limit: 500 } } }))
    .then((p) => (profiles = p.items))
    .catch((x) => (error = errorMessage(x)));

  async function signIn(secret: S['Secret'] | null, rememberUnlock = false) {
    error = '';
    try {
      await api(() =>
        client.POST('/api/v1/auth/sessions', {
          body: { user_id: chosen!.id, secret, device_name: 'Web browser', remember_unlock: rememberUnlock },
        }),
      );
      await refreshMe();
    } catch (x) {
      error = errorMessage(x);
      password = '';
      pad?.clear();
    }
  }

  function choose(p: S['Profile']) {
    chosen = p;
    usePassword = false;
    error = '';
    if (p.lock === 'none') signIn(null);
  }
</script>

<div class="wrap">
  {#if !chosen || (chosen.lock === 'none' && !usePassword)}
    <h2>Who's watching?</h2>
    <div class="profiles">
      {#each profiles as p (p.id)}
        <button class="profile" onclick={() => choose(p)}>
          <Avatar name={p.name} color={p.avatar_color} size={112} />
          <span class="name">{p.name}</span>
          <span class="dim small">{p.lock === 'pin' ? '🔒 PIN' : p.lock === 'pattern' ? '🔒 Pattern' : ' '}</span>
        </button>
      {/each}
    </div>
    <div class="err">{error}</div>
  {:else}
    <div class="unlock">
      <Avatar name={chosen.name} color={chosen.avatar_color} size={88} />
      <h2>{chosen.name}</h2>
      {#if usePassword}
        <form
          class="stack"
          style="width:100%"
          onsubmit={(e) => {
            e.preventDefault();
            signIn({ kind: 'password', value: password }, remember);
          }}
        >
          <!-- svelte-ignore a11y_autofocus -->
          <input type="password" bind:value={password} placeholder="Admin password" autocomplete="current-password" autofocus />
          <label class="check"><input type="checkbox" bind:checked={remember} /> Keep admin actions unlocked on this device (30 days)</label>
          <button disabled={!password}>Sign in</button>
        </form>
      {:else}
        <LockPad
          bind:this={pad}
          mode={chosen.lock === 'pin' ? 'pin' : 'pattern'}
          label={chosen.lock === 'pin' ? 'Enter PIN' : 'Enter pattern with the arrows or arrow keys'}
          onsubmit={(v) => signIn(typeof v === 'string' ? { kind: 'pin', value: v } : { kind: 'pattern', value: v })}
        />
      {/if}
      <div class="err">{error}</div>
      <div class="hstack">
        {#if chosen.has_password && !usePassword}
          <button class="link" onclick={() => (usePassword = true)}>Use admin password instead</button>
        {/if}
        <button class="link" onclick={() => (chosen = null)}>← Back</button>
      </div>
    </div>
  {/if}
</div>

<style>
  .wrap { min-height: 100vh; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 36px; padding: 24px; }
  .profiles { display: flex; flex-wrap: wrap; gap: 28px; justify-content: center; }
  .profile { background: none; border: 2px solid transparent; border-radius: 20px; padding: 14px; color: var(--text); flex-direction: column; font-weight: 500; }
  .profile:hover, .profile:focus-visible { border-color: var(--accent); outline: none; }
  .name { font-size: 17px; }
  .unlock { display: flex; flex-direction: column; align-items: center; gap: 14px; width: 340px; }
  .hstack { gap: 24px; }
</style>
