<script lang="ts">
  import TopBar from './components/TopBar.svelte';
  import Toasts from './components/Toasts.svelte';
  import UnlockDialog from './components/UnlockDialog.svelte';
  import Setup from './routes/Setup.svelte';
  import Picker from './routes/Picker.svelte';
  import Home from './routes/Home.svelte';
  import Devices from './routes/Devices.svelte';
  import Library from './routes/Library.svelte';
  import Series from './routes/Series.svelte';
  import Player from './routes/Player.svelte';
  import Admin from './routes/admin/Admin.svelte';
  import NotFound from './routes/NotFound.svelte';
  import BrowseLab from './routes/lab/BrowseLab.svelte';
  import { boot, session } from './lib/session.svelte';
  import { match, route } from './lib/router.svelte';
  import { errorMessage } from './lib/api/client';

  let bootError = $state('');
  boot().catch((e) => (bootError = errorMessage(e)));

  const series = $derived(match('/series/:id'));
  const library = $derived(match('/library/:id'));
  const play = $derived(match('/play/:id'));
</script>

{#if bootError}
  <div class="page"><div class="empty">Can't reach the Svala server: {bootError}</div></div>
{:else if session.setupRequired === null}
  <!-- loading -->
{:else if session.setupRequired}
  <Setup />
{:else if !session.me}
  <Picker />
{:else}
  <TopBar />
  <main>
    {#if route.path === '/'}
      <Home />
    {:else if library}
      {#key library.id}<Library id={Number(library.id)} />{/key}
    {:else if route.path === '/lab'}
      <BrowseLab />
    {:else if route.path === '/devices'}
      <Devices />
    {:else if series}
      {#key series.id}<Series id={Number(series.id)} />{/key}
    {:else if play}
      {#key play.id}<Player id={Number(play.id)} />{/key}
    {:else if route.path === '/admin' || route.path.startsWith('/admin/')}
      <Admin />
    {:else}
      <NotFound />
    {/if}
  </main>
{/if}

<UnlockDialog />
<Toasts />
