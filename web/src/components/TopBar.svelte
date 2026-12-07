<script lang="ts">
  import Avatar from './Avatar.svelte';
  import { route, navigate } from '../lib/router.svelte';
  import { isAdmin, session, signOut } from '../lib/session.svelte';
  import { ui } from '../lib/ui.svelte';
  import { libraries, loadLibraries } from '../lib/libraries.svelte';

  let menuOpen = $state(false);
  // Reload when the profile changes: each user sees their own libraries.
  $effect(() => {
    if (session.me?.user.id) loadLibraries();
  });
  const links = $derived([
    { href: '/', label: 'Home', active: route.path === '/' },
    ...libraries.list.map((l) => ({ href: `/library/${l.id}`, label: l.name, active: route.path === `/library/${l.id}` })),
    ...(isAdmin() ? [{ href: '/admin', label: 'Admin', active: route.path.startsWith('/admin') }] : []),
  ]);
  const showFilter = $derived(route.path.startsWith('/library/'));

  async function switchProfile() {
    menuOpen = false;
    await signOut();
    navigate('/');
  }
</script>

<header>
  <a class="logo" href="/">Svala</a>
  <nav>
    {#each links as l (l.href)}
      <a href={l.href} class:active={l.active}>{l.label}</a>
    {/each}
  </nav>
  <span class="spacer"></span>
  {#if showFilter}
    <input class="filter" placeholder="Filter…" bind:value={ui.filter} aria-label="Filter by title" />
  {/if}
  {#if session.me}
    <div class="me">
      <button class="ghost who" onclick={() => (menuOpen = !menuOpen)} aria-expanded={menuOpen}>
        <Avatar name={session.me.user.name} color={session.me.user.avatar_color} size={26} />
        {session.me.user.name}
      </button>
      {#if menuOpen}
        <div class="menu" role="menu">
          {#if session.me.elevated_until}
            <div class="dim small note">
              Admin actions unlocked{session.me.unlock_remembered ? ' on this device' : ''}
            </div>
          {/if}
          <a href="/devices" role="menuitem" onclick={() => (menuOpen = false)}>Your devices</a>
          <button class="link" role="menuitem" onclick={switchProfile}>Switch profile</button>
        </div>
      {/if}
    </div>
  {/if}
</header>

<style>
  header { position: sticky; top: 0; z-index: 10; display: flex; align-items: center; gap: 28px; padding: 12px 24px; background: rgb(13 15 20 / .92); backdrop-filter: blur(8px); border-bottom: 1px solid var(--line); }
  .logo { font-size: 20px; font-weight: 750; color: var(--text); letter-spacing: .02em; }
  nav { display: flex; gap: 20px; }
  nav a { color: var(--dim); font-weight: 500; }
  nav a.active, nav a:hover { color: var(--text); }
  .filter { width: 240px; }
  .me { position: relative; }
  .who { padding: 4px 12px 4px 4px; font-weight: 500; }
  .menu { position: absolute; right: 0; top: calc(100% + 6px); background: var(--panel-2); border: 1px solid var(--line); border-radius: 10px; padding: 12px 14px; min-width: 200px; display: flex; flex-direction: column; gap: 10px; box-shadow: 0 10px 30px rgb(0 0 0 / .4); }
  .note { border-bottom: 1px solid var(--line); padding-bottom: 8px; }
  @media (max-width: 700px) { .filter { display: none; } header { gap: 16px; padding: 10px 14px; } }
</style>
