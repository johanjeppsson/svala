<script lang="ts">
  import { api, client, errorMessage, type S } from '../../lib/api/client';
  import { toast } from '../../lib/toast.svelte';

  let settings = $state<S['Settings'] | null>(null);
  let interval = $state(60);
  let maxTranscodes = $state(2);
  let maxRemux = $state(8);

  api(() => client.GET('/api/v1/system/settings'))
    .then((s) => {
      settings = s;
      interval = s.library_scan_interval_minutes;
      maxTranscodes = s.max_transcodes;
      maxRemux = s.max_remux;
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

    <label class="panel check">
      <input
        type="checkbox"
        checked={settings.use_nfo_metadata}
        onchange={(e) => save({ use_nfo_metadata: e.currentTarget.checked }, 'NFO files')}
      />
      <span>
        <b>Use NFO files</b> <span class="dim small">(default: on)</span>
        <span class="d">
          Other media servers and tools (Kodi, Jellyfin, Sonarr, Radarr) can write <code>.nfo</code> files with titles,
          plots and ids next to the media. When on, Svala uses them. When off, names come only from file and folder
          names (and from the metadata provider once items are identified). Ids written into folder names, such as
          <code>[tmdbid-1234]</code>, are always used. Changes apply immediately.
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

    <div class="panel stack">
      <div>
        <b>Simultaneous streams</b> <span class="dim small">(defaults: 2 transcodes, 8 remuxes)</span>
        <span class="d">
          A <b>transcode</b> re-encodes the video because the device can't play it as it is (e.g. HEVC in a browser). Each
          one can keep a CPU core or more busy, so this limit protects playback that is already running: when it's reached,
          new playback that needs a transcode is refused until one ends. 0 allows only direct play and remuxing.
        </span>
        <span class="d">
          A <b>remux</b> repackages the video without re-encoding it (sometimes converting the audio). It's light, mostly
          reading the file. Direct play isn't limited. Lowering a limit doesn't stop anything already playing; the
          Dashboard shows what's running and why.
        </span>
      </div>
      <form
        class="hstack"
        onsubmit={(e) => {
          e.preventDefault();
          save({ max_transcodes: maxTranscodes, max_remux: maxRemux }, 'stream limits');
        }}
      >
        <input type="number" min="0" max="16" bind:value={maxTranscodes} style="width:90px" aria-label="Max transcodes" />
        <span class="dim">transcodes</span>
        <input type="number" min="1" max="64" bind:value={maxRemux} style="width:90px" aria-label="Max remuxes" />
        <span class="dim">remuxes</span>
        <button class="ghost" disabled={maxTranscodes === settings.max_transcodes && maxRemux === settings.max_remux}>Save</button>
      </form>
    </div>
  </div>
{/if}

<style>
  .d { display: block; color: var(--dim); font-size: 13px; margin-top: 4px; }
  p { margin: 6px 0 20px; }
</style>
