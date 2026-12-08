<script lang="ts">
  // A landscape card for an episode or movie (Continue watching, Next up).
  import type { S } from '../lib/api/client';
  import { epCode, episodeName, fmtTime } from '../lib/format';
  import Art from './Art.svelte';

  let { item, onhide, hideLabel = 'Remove' }: { item: S['Item']; onhide?: () => void; hideLabel?: string } = $props();
  const d = $derived(item.user_data);
  const pct = $derived(item.duration_seconds ? Math.min(100, (100 * d.position_seconds) / item.duration_seconds) : 0);
  const art = $derived(
    item.images.thumb ?? item.images.backdrop ?? item.series_images?.backdrop ?? item.series_images?.poster ?? item.images.poster,
  );
</script>

<div class="wrap">
<a class="card plain" href="/play/{item.id}">
  <Art url={art} title={item.series_title ?? item.title} ratio="16 / 9" width={260}>
    {#if d.position_seconds > 0}
      <div class="bar over"><div style:width="{pct}%"></div></div>
    {/if}
  </Art>
  <div class="t">{item.series_title ?? item.title}</div>
  <div class="dim small">
    {#if item.series_title}{epCode(item)}{episodeName(item) ? ` · ${episodeName(item)}` : ''}{:else}{item.year ?? ''}{/if}
    {#if d.position_seconds > 0 && item.duration_seconds} · {fmtTime(item.duration_seconds - d.position_seconds)} left{/if}
  </div>
</a>
{#if onhide}
  <button class="hide" type="button" onclick={onhide} title={hideLabel} aria-label="{hideLabel}: {item.series_title ?? item.title}">✕</button>
{/if}
</div>

<style>
  .wrap { position: relative; }
  .hide { position: absolute; top: 6px; right: 6px; width: 28px; height: 28px; padding: 0; justify-content: center; border-radius: 50%; background: rgb(0 0 0 / .65); border: none; color: #fff; font-size: 13px; opacity: 0; transition: opacity .15s; }
  .wrap:hover .hide, .hide:focus-visible { opacity: 1; }
  @media (hover: none) { .hide { opacity: 1; } }
  .t { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; margin-top: 8px; }
  .small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .over { position: absolute; left: 0; right: 0; bottom: 0; border-radius: 0; height: 4px; }
</style>
