<script lang="ts">
  import { toasts } from '../lib/toast.svelte';
</script>

<div class="toasts" aria-live="polite">
  {#each toasts as t (t.id)}
    <div class="toast {t.kind}">
      {t.text}
      {#if t.action}<button class="link" type="button" onclick={t.action.run}>{t.action.label}</button>{/if}
    </div>
  {/each}
</div>

<style>
  .toasts { position: fixed; bottom: 20px; right: 20px; display: flex; flex-direction: column; gap: 8px; z-index: 50; }
  .toast { background: var(--panel-2); border: 1px solid var(--line); border-left: 4px solid var(--ok); padding: 10px 16px; border-radius: 10px; max-width: 420px; box-shadow: 0 8px 24px rgb(0 0 0 / .4); }
  .toast.error { border-left-color: var(--bad); }
  .toast button { margin-left: 12px; font-weight: 600; }
</style>
