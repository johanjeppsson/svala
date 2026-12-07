<script lang="ts">
  import { api, client, errorMessage, type S } from '../../lib/api/client';
  import { toast } from '../../lib/toast.svelte';

  let settings = $state<S['Settings'] | null>(null);
  let interval = $state(60);

  api(() => client.GET('/api/v1/system/settings'))
    .then((s) => {
      settings = s;
      interval = s.library_scan_interval_minutes;
    })
    .catch((x) => toast(errorMessage(x), 'error'));

  async function save(patch: S['SettingsPatch'], what: string) {
    try {
      settings = await api(() => client.PATCH('/api/v1/system/settings', { body: patch }));
      toast(`Saved: ${what}`);
    } catch (x) {
      toast(errorMessage(x), 'error');
    }
  }
</script>

<h2>Settings</h2>
<p class="dim">Changes apply immediately and are kept across restarts.</p>

{#if settings}
  <div class="stack" style="max-width:760px">
    <label class="panel check">
      <input
        type="checkbox"
        checked={settings.background_subtitle_extraction}
        onchange={(e) => save({ background_subtitle_extraction: e.currentTarget.checked }, 'subtitle extraction')}
      />
      <span>
        <b>Pre-extract embedded subtitles in the background</b> <span class="dim small">(default: on)</span>
        <span class="d">
          Subtitles inside video files are spread through the whole file, so loading them the first time means reading the
          entire file (often 20–30 s over a network share). When on, the server extracts them ahead of time, newest files
          first, at low priority, and pauses whenever something is playing. When off, subtitles are extracted when you pick
          them.
        </span>
      </span>
    </label>

    <div class="panel stack">
      <div>
        <b>Automatic library rescans</b> <span class="dim small">(default: every 60 minutes)</span>
        <span class="d">
          Network shares don't tell the server when files change, so libraries are rescanned on a schedule to find new and
          removed files. Rescans only analyse new or changed files, so they're cheap. 0 turns them off; you can still scan
          from Libraries.
        </span>
      </div>
      <form
        class="hstack"
        onsubmit={(e) => {
          e.preventDefault();
          save({ library_scan_interval_minutes: interval }, 'rescan interval');
        }}
      >
        <input type="number" min="0" max="10080" bind:value={interval} style="width:120px" aria-label="Minutes between rescans" />
        <span class="dim">minutes</span>
        <button class="ghost" disabled={interval === settings.library_scan_interval_minutes}>Save</button>
      </form>
    </div>
  </div>
{/if}

<style>
  .d { display: block; color: var(--dim); font-size: 13px; margin-top: 4px; }
  p { margin: 6px 0 20px; }
</style>
