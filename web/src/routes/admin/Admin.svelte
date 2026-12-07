<script lang="ts">
  import Dashboard from './Dashboard.svelte';
  import Libraries from './Libraries.svelte';
  import Jobs from './Jobs.svelte';
  import Identification from './Identification.svelte';
  import Settings from './Settings.svelte';
  import Users from './Users.svelte';
  import { route, navigate } from '../../lib/router.svelte';
  import { isAdmin } from '../../lib/session.svelte';

  const tabs = [
    { path: '/admin/dashboard', label: 'Dashboard' },
    { path: '/admin/libraries', label: 'Libraries' },
    { path: '/admin/identification', label: 'Identification' },
    { path: '/admin/jobs', label: 'Jobs' },
    { path: '/admin/profiles', label: 'Profiles' },
    { path: '/admin/settings', label: 'Settings' },
  ];
  $effect(() => {
    if (route.path === '/admin' || route.path === '/admin/') navigate('/admin/dashboard', true);
  });
</script>

<div class="page">
  {#if !isAdmin()}
    <div class="empty">Only admins can see this page.</div>
  {:else}
    <nav class="tabs">
      {#each tabs as t (t.path)}<a href={t.path} class:active={route.path === t.path}>{t.label}</a>{/each}
    </nav>
    {#if route.path === '/admin/dashboard'}<Dashboard />
    {:else if route.path === '/admin/libraries'}<Libraries />
    {:else if route.path === '/admin/identification'}<Identification />
    {:else if route.path === '/admin/jobs'}<Jobs />
    {:else if route.path === '/admin/profiles'}<Users />
    {:else if route.path === '/admin/settings'}<Settings />
    {:else}<div class="empty">Nothing here.</div>{/if}
  {/if}
</div>

<style>
  .tabs { display: flex; gap: 22px; border-bottom: 1px solid var(--line); margin-bottom: 22px; }
  .tabs a { color: var(--dim); padding: 8px 0; border-bottom: 2px solid transparent; }
  .tabs a.active { color: var(--text); border-bottom-color: var(--accent); }
</style>
