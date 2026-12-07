<script lang="ts">
  import { api, client, errorMessage } from '../lib/api/client';
  import { toast } from '../lib/toast.svelte';

  let {
    kind,
    id,
    played,
    onchange,
  }: { kind: 'item' | 'series'; id: number; played: boolean; onchange: () => void } = $props();

  async function toggle(e: MouseEvent) {
    e.preventDefault();
    e.stopPropagation();
    const params = { params: { path: { id } } };
    try {
      if (kind === 'item') {
        await api(() => (played ? client.DELETE('/api/v1/me/items/{id}/played', params) : client.PUT('/api/v1/me/items/{id}/played', params)));
      } else {
        await api(() => (played ? client.DELETE('/api/v1/me/series/{id}/played', params) : client.PUT('/api/v1/me/series/{id}/played', params)));
      }
      onchange();
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
</script>

<button
  class="tick"
  class:on={played}
  onclick={toggle}
  title={played ? 'Watched · click to mark unwatched' : 'Mark watched'}
  aria-pressed={played}
  aria-label={played ? 'Mark unwatched' : 'Mark watched'}>✓</button
>

<style>
  .tick { background: none; border: 1px solid var(--line); color: var(--line); width: 28px; height: 28px; padding: 0; justify-content: center; border-radius: 50%; flex: none; font-size: 14px; }
  .tick:hover { color: var(--accent); border-color: var(--accent); }
  .tick.on { color: var(--accent-ink); background: var(--ok); border-color: var(--ok); }
</style>
