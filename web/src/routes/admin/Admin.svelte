<script lang="ts">
  import Libraries from './Libraries.svelte';
  import { route, navigate } from '../../lib/router.svelte';
  import { isAdmin } from '../../lib/session.svelte';

  const tabs = [{ path: '/admin/libraries', label: 'Libraries' }];
  $effect(() => {
    if (route.path === '/admin' || route.path === '/admin/') navigate('/admin/libraries', true);
  });
</script>

<div class="page">
  {#if !isAdmin()}
    <div class="empty">Only admins can see this page.</div>
  {:else}
    <nav class="tabs">
      {#each tabs as t (t.path)}<a href={t.path} class:active={route.path === t.path}>{t.label}</a>{/each}
    </nav>
    {#if route.path === '/admin/libraries'}<Libraries />{/if}
  {/if}
</div>

<style>
  .tabs { display: flex; gap: 22px; border-bottom: 1px solid var(--line); margin-bottom: 22px; }
  .tabs a { color: var(--dim); padding: 8px 0; border-bottom: 2px solid transparent; }
  .tabs a.active { color: var(--text); border-bottom-color: var(--accent); }
</style>
