<script lang="ts">
  import Art from './Art.svelte';
  import WatchedToggle from './WatchedToggle.svelte';
  import type { S } from '../lib/api/client';
  import { fmtTime, videoLabel } from '../lib/format';

  let { movie: m, onchange }: { movie: S['Item']; onchange?: () => void } = $props();
</script>

<a class="card plain" href="/play/{m.id}">
  <Art url={m.images.poster} title={m.title}>
    <div class="toggle"><WatchedToggle kind="item" id={m.id} played={m.user_data.played} onchange={() => onchange?.()} /></div>
    {#if m.user_data.position_seconds > 0 && m.duration_seconds}
      <div class="bar over"><div style:width="{(100 * m.user_data.position_seconds) / m.duration_seconds}%"></div></div>
    {/if}
  </Art>
  <div class="t">{m.title}</div>
  <div class="dim small">
    {[m.year, videoLabel(m.video), m.duration_seconds ? fmtTime(m.duration_seconds) : null].filter(Boolean).join(' · ')}
  </div>
</a>

<style>
  .t { font-weight: 600; margin-top: 8px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .over { position: absolute; left: 0; right: 0; bottom: 0; border-radius: 0; }
  .toggle { position: absolute; top: 6px; right: 6px; background: rgb(13 15 20 / .7); border-radius: 50%; }
</style>
