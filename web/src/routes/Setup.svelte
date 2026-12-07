<script lang="ts">
  import { api, client, errorMessage } from '../lib/api/client';
  import { boot } from '../lib/session.svelte';

  let name = $state('');
  let password = $state('');
  let error = $state('');

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    try {
      await api(() => client.POST('/api/v1/setup', { body: { name, password, device_name: 'Web browser' } }));
      await boot();
    } catch (x) {
      error = errorMessage(x);
    }
  }
</script>

<div class="center">
  <h2>Welcome to Svala</h2>
  <p class="dim">Create the admin profile. Its password unlocks admin actions like adding libraries and managing profiles.</p>
  <form class="stack" onsubmit={submit}>
    <label class="field">Your name <input bind:value={name} required maxlength="40" autocomplete="name" /></label>
    <label class="field"
      >Admin password <input type="password" bind:value={password} required minlength="8" autocomplete="new-password" /></label
    >
    <div class="err">{error}</div>
    <button>Create admin</button>
  </form>
</div>

<style>
  .center { max-width: 420px; margin: 12vh auto 0; padding: 0 20px; }
  p { margin: 8px 0 24px; }
</style>
