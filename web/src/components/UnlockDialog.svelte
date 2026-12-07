<script lang="ts">
  import Modal from './Modal.svelte';
  import { api, client, errorMessage, ApiError } from '../lib/api/client';
  import { refreshMe, session } from '../lib/session.svelte';
  import { finishUnlock, unlock } from '../lib/unlock.svelte';

  let password = $state('');
  let remember = $state(false);
  let error = $state('');
  let busy = $state(false);

  $effect(() => {
    if (unlock.open) {
      password = '';
      remember = false;
      error = '';
    }
  });

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    busy = true;
    try {
      await api(
        () => client.POST('/api/v1/auth/sessions/current/elevate', { body: { password, remember_unlock: remember } }),
        true,
      );
      await refreshMe();
      finishUnlock(true);
    } catch (x) {
      error = errorMessage(x);
      password = '';
      if (x instanceof ApiError && !['invalid_credentials', 'too_many_attempts'].includes(x.code ?? '')) finishUnlock(false);
    } finally {
      busy = false;
    }
  }
</script>

<Modal open={unlock.open} title="Unlock admin actions" onclose={() => finishUnlock(false)} width={420}>
  <form class="stack" onsubmit={submit}>
    <p class="dim small" style="margin:0">Enter the admin password for {session.me?.user.name}.</p>
    <!-- svelte-ignore a11y_autofocus -->
    <input type="password" bind:value={password} autocomplete="current-password" required autofocus aria-label="Password" />
    <label class="check">
      <input type="checkbox" bind:checked={remember} />
      <span>Remember on this device for 30 days<br /><span class="dim small"
          >Otherwise it locks after 15 minutes without admin activity. Don't use this on shared devices like the TV.</span
        ></span>
    </label>
    <div class="err">{error}</div>
    <div class="hstack">
      <span class="spacer"></span>
      <button class="ghost" type="button" onclick={() => finishUnlock(false)}>Cancel</button>
      <button disabled={busy || !password}>Unlock</button>
    </div>
  </form>
</Modal>
