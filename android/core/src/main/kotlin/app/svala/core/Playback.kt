package app.svala.core

import android.content.Context
import androidx.annotation.OptIn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import android.net.Uri
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.Tracks
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Playing one item, the same way in every app: the server's playback plan, seeking (by
 * restarting the stream when the plan says so), subtitles, switching audio and progress
 * reports. The apps only draw controls around [player].
 *
 * [scope] outlives the screen (the app's), so the last progress report gets through.
 * [onEnded] runs when the item has played to the end.
 */
@OptIn(UnstableApi::class)
class Playback(
    context: Context,
    private val api: SvalaApi,
    val item: Item,
    initialPlan: PlaybackPlan,
    private val startAt: Double,
    private val capabilities: ClientCapabilities,
    private val scope: CoroutineScope,
    private val onEnded: () -> Unit,
) {
    val player: ExoPlayer = ExoPlayer.Builder(context)
        .setMediaSourceFactory(DefaultMediaSourceFactory(OkHttpDataSource.Factory(api.http)))
        .build()

    var plan by mutableStateOf(initialPlan)
        private set

    /** Where the current stream starts within the item (restarted streams), in seconds. */
    private var offset = 0.0

    /** Seconds into the item, updated by [run]. */
    var position by mutableDoubleStateOf(startAt)
        private set
    var playing by mutableStateOf(true)
        private set

    /** The chosen subtitle track's id, or null for none. Forced subtitles start on. */
    var subtitle by mutableStateOf(initialPlan.subtitles.firstOrNull { it.forced && it.url != null }?.id)
        private set
    var error by mutableStateOf<String?>(null)
        private set

    /** Embedded subtitles are extracted from the whole file on first use; say so while waiting. */
    private var subsReady by mutableStateOf(initialPlan.subtitlesReady)
    val waitingForSubtitles: Boolean
        get() = !subsReady && plan.subtitles.any { it.id == subtitle && it.source == "embedded" }

    val duration: Double get() = plan.durationSeconds ?: item.durationSeconds ?: 0.0

    fun now(): Double = offset + player.currentPosition / 1000.0

    private val listener = object : Player.Listener {
        override fun onTracksChanged(tracks: Tracks) = applySubtitle(tracks)
        override fun onIsPlayingChanged(isPlaying: Boolean) {
            playing = isPlaying
            if (!isPlaying) report()
        }
        override fun onPlaybackStateChanged(state: Int) {
            if (state == Player.STATE_ENDED) {
                report(duration)
                onEnded()
            }
        }
        override fun onPlayerError(e: PlaybackException) {
            error = "${e.errorCodeName}: ${e.cause?.message ?: e.message}"
        }
    }

    /** Starts playing at the start position. */
    fun start() {
        player.addListener(listener)
        load(startAt)
    }

    /** Reports where playback stopped and frees the player. */
    fun release() {
        report()
        player.removeListener(listener)
        player.release()
    }

    /** Keeps [position] current and reports progress every 10 s while playing. Runs until cancelled. */
    suspend fun run() {
        var last = 0L
        while (true) {
            position = now()
            if (player.isPlaying && System.currentTimeMillis() - last > 10_000) {
                last = System.currentTimeMillis()
                report()
            }
            delay(500)
        }
    }

    fun togglePlay() = if (player.isPlaying) player.pause() else player.play()

    fun seekTo(t: Double) {
        val target = t.coerceIn(0.0, (duration - 1).coerceAtLeast(0.0))
        if (plan.seekMethod == SeekMethod.Restart) load(target) else player.seekTo(((target - offset) * 1000).toLong())
        position = target
    }

    fun selectSubtitle(id: String?) {
        subtitle = id
        applySubtitle()
    }

    fun selectAudio(index: Int) {
        if (plan.mode == PlaybackMode.DirectPlay) {
            // The player has every track: pick the matching one (same order as in the file).
            val k = plan.audioStreams.sortedBy { it.index }.indexOfFirst { it.index == index }
            val groups = player.currentTracks.groups.filter { it.type == C.TRACK_TYPE_AUDIO }
            groups.getOrNull(k)?.let { g ->
                player.trackSelectionParameters = player.trackSelectionParameters.buildUpon()
                    .setOverrideForType(TrackSelectionOverride(g.mediaTrackGroup, 0)).build()
            }
            plan = plan.copy(audioStreams = plan.audioStreams.map { it.copy(selected = it.index == index) })
        } else {
            // The stream carries one audio track: ask for a stream with the other.
            val at = now()
            scope.launch {
                try {
                    plan = api.playbackPlan(item.id, PlaybackPlanRequest(capabilities, index))
                    load(at)
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    error = e.message
                }
            }
        }
    }

    private fun report(at: Double = now()) {
        val id = item.id
        scope.launch { runCatching { api.reportProgress(id, at) } }
    }

    private fun applySubtitle(tracks: Tracks = player.currentTracks) {
        val b = player.trackSelectionParameters.buildUpon()
        val group = subtitle?.let { want ->
            tracks.groups.firstOrNull { g ->
                g.type == C.TRACK_TYPE_TEXT && (0 until g.length).any { g.getTrackFormat(it).id?.endsWith(want) == true }
            }
        }
        if (group == null) {
            b.setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
        } else {
            subsReady = true
            b.setTrackTypeDisabled(C.TRACK_TYPE_TEXT, false).setOverrideForType(TrackSelectionOverride(group.mediaTrackGroup, 0))
        }
        player.trackSelectionParameters = b.build()
    }

    private fun load(at: Double) {
        val restart = plan.seekMethod == SeekMethod.Restart
        offset = if (restart) at else 0.0
        fun from(u: String) = api.resolve(u).let { if (restart && at > 0) withParam(it, "start_seconds", "%.1f".format(java.util.Locale.ROOT, at)) else it }
        val subs = plan.subtitles.mapNotNull { s ->
            val u = s.url ?: return@mapNotNull null
            MediaItem.SubtitleConfiguration.Builder(Uri.parse(from(u)))
                .setId(s.id)
                .setMimeType(MimeTypes.TEXT_VTT)
                .setLanguage(s.language)
                .setLabel(s.label)
                .setSelectionFlags(if (s.forced) C.SELECTION_FLAG_FORCED else 0)
                .build()
        }
        val media = MediaItem.Builder().setUri(from(plan.url)).setSubtitleConfigurations(subs).build()
        if (restart) player.setMediaItem(media) else player.setMediaItem(media, (at * 1000).toLong())
        player.prepare()
        player.playWhenReady = true
        position = at
    }

    private fun withParam(url: String, key: String, value: String) =
        url + (if ('?' in url) "&" else "?") + "$key=$value"
}
