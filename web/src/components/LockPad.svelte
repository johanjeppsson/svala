<script lang="ts">
  // PIN pad or D-pad pattern entry. Works with mouse/touch, number keys and arrow keys.
  import type { S } from '../lib/api/client';

  type Direction = S['Direction'];
  let {
    mode,
    onsubmit,
    label = '',
  }: { mode: 'pin' | 'pattern'; onsubmit: (value: string | Direction[]) => void; label?: string } = $props();

  let entered = $state<string[]>([]);
  export function clear() {
    entered = [];
  }

  const ARROWS: Record<string, string> = { up: '↑', down: '↓', left: '←', right: '→' };
  const keys = $derived(
    mode === 'pin' ? ['1', '2', '3', '4', '5', '6', '7', '8', '9', '⌫', '0', '✓'] : ['', 'up', '', 'left', '⌫', 'right', '', 'down', '✓'],
  );

  function press(k: string) {
    if (k === '⌫') entered.pop();
    else if (k === '✓') {
      if (entered.length >= 4) onsubmit(mode === 'pin' ? entered.join('') : (entered as Direction[]));
    } else if (entered.length < 8) entered.push(k);
  }

  function onkeydown(e: KeyboardEvent) {
    if ((e.target as HTMLElement).closest('input, select, textarea')) return;
    const arrow = ({ ArrowUp: 'up', ArrowDown: 'down', ArrowLeft: 'left', ArrowRight: 'right' } as Record<string, string>)[e.key];
    if (mode === 'pattern' && arrow) press(arrow);
    else if (mode === 'pin' && /^[0-9]$/.test(e.key)) press(e.key);
    else if (e.key === 'Backspace') press('⌫');
    else if (e.key === 'Enter') press('✓');
    else return;
    e.preventDefault();
  }
</script>

<svelte:window {onkeydown} />

<div class="lockpad">
  {#if label}<div class="dim">{label}</div>{/if}
  <div class="dots" aria-live="polite">
    {#each entered as k, i (i)}<span>{mode === 'pin' ? '●' : ARROWS[k]}</span>{/each}
    {#if !entered.length}<span class="dim small">{mode === 'pin' ? '4–8 digits' : '4–8 arrows'}</span>{/if}
  </div>
  <div class="pad">
    {#each keys as k, i (i)}
      {#if k}
        <button type="button" class="ghost" class:ok={k === '✓'} onclick={() => press(k)} disabled={k === '✓' && entered.length < 4}
          >{ARROWS[k] ?? k}</button
        >
      {:else}<span></span>{/if}
    {/each}
  </div>
</div>

<style>
  .lockpad { display: flex; flex-direction: column; align-items: center; gap: 12px; }
  .dots { display: flex; gap: 10px; min-height: 34px; font-size: 22px; align-items: center; }
  .pad { display: grid; grid-template-columns: repeat(3, 68px); gap: 10px; }
  .pad button { height: 68px; font-size: 24px; justify-content: center; border-radius: 14px; }
  .pad button.ok { color: var(--ok); }
</style>
