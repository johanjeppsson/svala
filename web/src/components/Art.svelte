<script lang="ts">
  // An artwork image at a fixed aspect ratio, with a quiet placeholder (the title) when there is
  // none or it fails to load.
  import { sized, srcset } from '../lib/images';

  let {
    url,
    title,
    ratio = '2 / 3',
    width = 200,
    children,
  }: { url?: string | null; title: string; ratio?: string; width?: number; children?: import('svelte').Snippet } =
    $props();
  let failed = $state(false);
</script>

<div class="art" style:aspect-ratio={ratio}>
  {#if url && !failed}
    <img src={sized(url, width)} srcset={srcset(url, width)} alt="" loading="lazy" decoding="async" onerror={() => (failed = true)} />
  {:else}
    <div class="ph"><span>{title}</span></div>
  {/if}
  {@render children?.()}
</div>

<style>
  .art { position: relative; width: 100%; border-radius: 10px; overflow: hidden; background: var(--panel-2); }
  img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .ph { position: absolute; inset: 0; display: grid; place-items: center; padding: 12px; text-align: center;
    background: linear-gradient(160deg, #1c2230, #12151c); color: var(--dim); font-weight: 600; font-size: 14px; }
  .ph span { display: -webkit-box; -webkit-line-clamp: 4; line-clamp: 4; -webkit-box-orient: vertical; overflow: hidden; }
</style>
