<script lang="ts">
  import type { Snippet } from 'svelte';

  let {
    open,
    title,
    onclose,
    children,
    width = 460,
  }: { open: boolean; title: string; onclose: () => void; children: Snippet; width?: number } = $props();
  let dialog = $state<HTMLDialogElement>();

  $effect(() => {
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    else if (!open && dialog.open) dialog.close();
  });
</script>

<dialog
  bind:this={dialog}
  style:width="min({width}px, 94vw)"
  oncancel={(e) => {
    e.preventDefault();
    onclose();
  }}
>
  {#if open}
    <header>
      <h3>{title}</h3>
      <button class="ghost close" type="button" onclick={onclose} aria-label="Close">✕</button>
    </header>
    {@render children()}
  {/if}
</dialog>

<style>
  dialog { background: var(--panel); color: var(--text); border: 1px solid var(--line); border-radius: 16px; padding: 22px; }
  dialog::backdrop { background: rgb(0 0 0 / .65); backdrop-filter: blur(2px); }
  header { display: flex; align-items: center; margin-bottom: 16px; }
  h3 { font-size: 18px; flex: 1; }
  .close { padding: 4px 10px; }
</style>
