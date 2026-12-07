<script lang="ts">
  // Choose a profile lock: none, a PIN, or a D-pad pattern.
  import type { S } from '../lib/api/client';

  let { value = $bindable() }: { value: S['LockRequest'] } = $props();
  let kind = $state<'none' | 'pin' | 'pattern'>(value.kind);
  let pin = $state(value.kind === 'pin' ? value.value : '');
  let pattern = $state<S['Direction'][]>(value.kind === 'pattern' ? [...value.value] : []);
  const ARROWS = { up: '↑', down: '↓', left: '←', right: '→' } as const;

  $effect(() => {
    value = kind === 'none' ? { kind } : kind === 'pin' ? { kind, value: pin } : { kind, value: [...pattern] };
  });
</script>

<div class="stack">
  <div class="seg" role="radiogroup" aria-label="Lock">
    {#each [['none', 'No lock'], ['pin', 'PIN'], ['pattern', 'Pattern']] as [k, label] (k)}
      <button type="button" class="ghost" class:on={kind === k} role="radio" aria-checked={kind === k}
        onclick={() => (kind = k as typeof kind)}>{label}</button>
    {/each}
  </div>
  {#if kind === 'none'}
    <span class="dim small">Anyone can pick this profile. Good for kids.</span>
  {:else if kind === 'pin'}
    <input type="password" inputmode="numeric" pattern="[0-9]{'{'}4,8{'}'}" maxlength="8" placeholder="4–8 digits"
      bind:value={pin} autocomplete="off" aria-label="PIN" />
  {:else}
    <div class="hstack">
      {#each Object.entries(ARROWS) as [d, a] (d)}
        <button type="button" class="ghost arrow" disabled={pattern.length >= 8}
          onclick={() => pattern.push(d as S['Direction'])} aria-label={d}>{a}</button>
      {/each}
      <button type="button" class="link" onclick={() => (pattern = [])}>Clear</button>
    </div>
    <div class="seq">
      {#each pattern as d, i (i)}<span>{ARROWS[d]}</span>{:else}<span class="dim small">Press 4–8 arrows, like on a TV remote</span>{/each}
    </div>
  {/if}
</div>

<style>
  .seg { display: flex; gap: 6px; }
  .seg .on { border-color: var(--accent); color: var(--accent); }
  .arrow { width: 44px; justify-content: center; font-size: 18px; }
  .seq { display: flex; gap: 8px; font-size: 20px; min-height: 30px; align-items: center; }
</style>
