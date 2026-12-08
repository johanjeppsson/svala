package app.svala.tv.ui

import androidx.core.net.toUri
import androidx.annotation.OptIn
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.nativeKeyCode
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.viewModelScope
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
import androidx.media3.ui.PlayerView
import androidx.tv.material3.Button
import androidx.tv.material3.ListItem
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.OutlinedButton
import androidx.tv.material3.Text
import app.svala.core.Item
import app.svala.core.ItemKind
import app.svala.core.PlaybackMode
import app.svala.core.PlaybackPlan
import app.svala.core.PlaybackPlanRequest
import app.svala.core.SeekMethod
import app.svala.core.SvalaApi
import app.svala.tv.Screen
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** Plays an item: asks where to start, then plays with D-pad controls. */
@Composable
fun PlayerScreen(itemId: Long) {
    val app = LocalApp.current
    val api = app.api ?: return
    var item by remember { mutableStateOf<Item?>(null) }
    var plan by remember { mutableStateOf<PlaybackPlan?>(null) }
    var startAt by remember { mutableStateOf<Double?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(itemId) {
        try {
            val it = api.item(itemId)
            item = it
            plan = api.playbackPlan(itemId, PlaybackPlanRequest(app.capabilities))
            if (it.userData.positionSeconds <= 0 || it.userData.played) startAt = 0.0
        } catch (e: Exception) {
            error = e.message
        }
    }
    val i = item
    val p = plan
    when {
        error != null -> Message("Can't play this: $error")
        i == null || p == null -> Message("Loading…")
        startAt == null -> ResumePrompt(i) { startAt = it }
        else -> VideoPlayer(api, i, p, startAt!!)
    }
}

@Composable
private fun Message(text: String) =
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { Text(text, color = Dim) }

@Composable
private fun ResumePrompt(item: Item, choose: (Double) -> Unit) {
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    Column(
        Modifier.fillMaxSize().padding(64.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(title(item), style = MaterialTheme.typography.headlineSmall)
        Button(onClick = { choose(item.userData.positionSeconds) }, modifier = Modifier.focusRequester(focus)) {
            Text("Resume from ${clock(item.userData.positionSeconds)}")
        }
        OutlinedButton(onClick = { choose(0.0) }) { Text("Start from the beginning") }
    }
}

private fun title(i: Item) =
    if (i.kind == ItemKind.Episode) {
        listOfNotNull(i.seriesTitle, epCode(i.seasonNumber, i.episodeNumber), i.episodeName()).joinToString(" · ")
    } else {
        listOfNotNull(i.title, i.part?.let { "Part $it" }).joinToString(" · ")
    }

private fun withParam(url: String, key: String, value: String) =
    url + (if ('?' in url) "&" else "?") + "$key=$value"

private val MODE_LABEL = mapOf(
    PlaybackMode.DirectPlay to "Direct play",
    PlaybackMode.Remux to "Remux",
    PlaybackMode.AudioTranscode to "Audio converted",
    PlaybackMode.FullTranscode to "Converted",
)

@OptIn(UnstableApi::class)
@Composable
private fun VideoPlayer(api: SvalaApi, item: Item, initialPlan: PlaybackPlan, startAt: Double) {
    val app = LocalApp.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var plan by remember { mutableStateOf(initialPlan) }
    // Where the current stream starts within the item (restarted streams), in seconds.
    var offset by remember { mutableDoubleStateOf(0.0) }
    var position by remember { mutableDoubleStateOf(startAt) }
    var playing by remember { mutableStateOf(true) }
    var overlay by remember { mutableStateOf(true) }
    var menu by remember { mutableStateOf(false) }
    var seekTarget by remember { mutableStateOf<Double?>(null) }
    var subtitle by remember { mutableStateOf(initialPlan.subtitles.firstOrNull { it.forced && it.url != null }?.id) }
    var error by remember { mutableStateOf<String?>(null) }
    // Embedded subtitles are extracted from the whole file on first use; say so while waiting.
    var subsReady by remember { mutableStateOf(initialPlan.subtitlesReady) }
    var poke by remember { mutableIntStateOf(0) } // restarts the overlay's hide timer
    val focus = remember { FocusRequester() }

    val player = remember {
        ExoPlayer.Builder(context)
            .setMediaSourceFactory(DefaultMediaSourceFactory(OkHttpDataSource.Factory(api.http)))
            .build()
    }
    val duration = plan.durationSeconds ?: item.durationSeconds ?: 0.0
    fun now() = offset + player.currentPosition / 1000.0

    fun applySubtitle(tracks: Tracks = player.currentTracks) {
        val b = player.trackSelectionParameters.buildUpon()
        val id = subtitle
        val group = id?.let { want ->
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

    fun load(at: Double) {
        val restart = plan.seekMethod == SeekMethod.Restart
        offset = if (restart) at else 0.0
        val url = api.resolve(plan.url).let { if (restart && at > 0) withParam(it, "start_seconds", "%.1f".format(at)) else it }
        val subs = plan.subtitles.mapNotNull { s ->
            val u = s.url ?: return@mapNotNull null
            MediaItem.SubtitleConfiguration.Builder(
                api.resolve(u).let { if (restart && at > 0) withParam(it, "start_seconds", "%.1f".format(at)) else it }.toUri(),
            )
                .setId(s.id)
                .setMimeType(MimeTypes.TEXT_VTT)
                .setLanguage(s.language)
                .setLabel(s.label)
                .setSelectionFlags(if (s.forced) C.SELECTION_FLAG_FORCED else 0)
                .build()
        }
        val media = MediaItem.Builder().setUri(url).setSubtitleConfigurations(subs).build()
        if (restart) player.setMediaItem(media) else player.setMediaItem(media, (at * 1000).toLong())
        player.prepare()
        player.playWhenReady = true
        position = at
    }

    fun report(at: Double = now()) {
        val id = item.id
        app.viewModelScope.launch { runCatching { api.reportProgress(id, at) } }
    }

    fun seekTo(t: Double) {
        val target = t.coerceIn(0.0, (duration - 1).coerceAtLeast(0.0))
        if (plan.seekMethod == SeekMethod.Restart) load(target) else player.seekTo(((target - offset) * 1000).toLong())
        position = target
    }

    fun switchAudio(index: Int) {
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
                    plan = api.playbackPlan(item.id, PlaybackPlanRequest(app.capabilities, index))
                    load(at)
                } catch (e: Exception) {
                    error = e.message
                }
            }
        }
    }

    DisposableEffect(Unit) {
        val listener = object : Player.Listener {
            override fun onTracksChanged(tracks: Tracks) = applySubtitle(tracks)
            override fun onIsPlayingChanged(isPlaying: Boolean) {
                playing = isPlaying
                if (!isPlaying) report()
            }
            override fun onPlaybackStateChanged(state: Int) {
                if (state == Player.STATE_ENDED) {
                    report(duration)
                    // A film split over several files plays on into the next part.
                    val next = item.nextPartId
                    if (next != null) app.replace(Screen.Player(next)) else app.back()
                }
            }
            override fun onPlayerError(e: PlaybackException) {
                error = "${e.errorCodeName}: ${e.cause?.message ?: e.message}"
            }
        }
        player.addListener(listener)
        load(startAt)
        onDispose {
            report()
            player.removeListener(listener)
            player.release()
        }
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
    // Position for the overlay, and progress reports every 10 s while playing.
    LaunchedEffect(Unit) {
        var last = 0L
        while (true) {
            if (seekTarget == null) position = now()
            if (player.isPlaying && System.currentTimeMillis() - last > 10_000) {
                last = System.currentTimeMillis()
                report()
            }
            delay(500)
        }
    }
    // Seeks gather while the arrows are pressed, then happen at once.
    LaunchedEffect(seekTarget) {
        val t = seekTarget ?: return@LaunchedEffect
        delay(700)
        seekTo(t)
        seekTarget = null
    }
    LaunchedEffect(overlay, playing, poke, menu) {
        if (overlay && playing && !menu) {
            delay(4000)
            overlay = false
        }
    }
    LaunchedEffect(subtitle) { applySubtitle() }

    fun nudge(seconds: Double) {
        overlay = true
        poke++
        seekTarget = ((seekTarget ?: position) + seconds).coerceIn(0.0, duration.coerceAtLeast(0.0))
    }

    Box(
        Modifier
            .fillMaxSize()
            .background(Color.Black)
            .focusRequester(focus)
            .onPreviewKeyEvent { e ->
                if (menu || e.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                val fast = e.nativeKeyEvent.repeatCount > 4
                when (e.key) {
                    Key.DirectionLeft -> nudge(if (fast) -30.0 else -10.0)
                    Key.DirectionRight -> nudge(if (fast) 30.0 else 10.0)
                    Key.MediaRewind -> nudge(-30.0)
                    Key.MediaFastForward -> nudge(30.0)
                    Key.DirectionCenter, Key.Enter, Key.MediaPlayPause, Key.Spacebar -> {
                        if (player.isPlaying) player.pause() else player.play()
                        overlay = true
                        poke++
                    }
                    Key.MediaPlay -> player.play()
                    Key.MediaPause -> player.pause()
                    Key.DirectionDown, Key.Menu -> { menu = true; overlay = true }
                    Key.DirectionUp -> { overlay = true; poke++ }
                    else -> return@onPreviewKeyEvent false
                }
                true
            }
            .focusable(),
    ) {
        AndroidView(
            factory = { PlayerView(it).apply { useController = false; keepScreenOn = true; this.player = player } },
            modifier = Modifier.fillMaxSize(),
        )
        error?.let {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Text("Playback failed: $it", color = Bad, modifier = Modifier.background(Color(0xCC000000)).padding(20.dp))
            }
        }
        val waitingForSubs = !subsReady && plan.subtitles.any { it.id == subtitle && it.source == "embedded" }
        if (waitingForSubs) {
            Text(
                "Extracting subtitles from the file… (first time only, can take ~30 s)",
                color = Dim,
                modifier = Modifier.align(Alignment.TopEnd).padding(32.dp).background(Color(0xCC000000)).padding(horizontal = 16.dp, vertical = 10.dp),
            )
        }
        if (overlay) {
            Column(
                Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .background(Brush.verticalGradient(listOf(Color.Transparent, Color(0xE6000000))))
                    .padding(start = 48.dp, end = 48.dp, top = 60.dp, bottom = 32.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(title(item), style = MaterialTheme.typography.titleLarge)
                val shown = seekTarget ?: position
                Progress(if (duration > 0) (shown / duration).toFloat() else 0f)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        (if (!playing && seekTarget == null) "⏸  " else "") + clock(shown) + (seekTarget?.let { "  (${if (it >= position) "+" else "−"}${clock(kotlin.math.abs(it - position))})" } ?: ""),
                    )
                    Spacer(Modifier.weight(1f))
                    Text("${MODE_LABEL[plan.mode]} · ◀ ▶ seek · OK pause · ▼ audio & subtitles", color = Dim)
                    Spacer(Modifier.width(24.dp))
                    Text(clock(duration))
                }
            }
        }
        if (menu) {
            TrackMenu(
                plan = plan,
                subtitle = subtitle,
                onAudio = { switchAudio(it); menu = false },
                onSubtitle = { subtitle = it; menu = false },
                onClose = { menu = false; focus.requestFocus() },
            )
        }
    }
}

@Composable
private fun TrackMenu(
    plan: PlaybackPlan,
    subtitle: String?,
    onAudio: (Int) -> Unit,
    onSubtitle: (String?) -> Unit,
    onClose: () -> Unit,
) {
    val first = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { first.requestFocus() } }
    androidx.activity.compose.BackHandler { onClose() }
    Row(Modifier.fillMaxSize()) {
        Spacer(Modifier.weight(1f))
        LazyColumn(
            Modifier.width(420.dp).fillMaxHeight().background(Background.copy(alpha = 0.95f)).padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            item { Text("Audio", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(vertical = 8.dp)) }
            items(plan.audioStreams, key = { "a${it.index}" }) { a ->
                ListItem(
                    selected = a.selected,
                    onClick = { onAudio(a.index) },
                    headlineContent = { Text(a.label) },
                    modifier = if (a.selected) Modifier.focusRequester(first) else Modifier,
                )
            }
            item { Text("Subtitles", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = 16.dp, bottom = 8.dp)) }
            item {
                ListItem(selected = subtitle == null, onClick = { onSubtitle(null) }, headlineContent = { Text("Off") })
            }
            items(plan.subtitles, key = { "s${it.id}" }) { s ->
                ListItem(
                    selected = s.id == subtitle,
                    enabled = s.url != null,
                    onClick = { onSubtitle(s.id) },
                    headlineContent = { Text(s.label) },
                    supportingContent = s.unavailableReason?.let { r -> { Text(r) } },
                )
            }
        }
    }
}
