package app.svala.tv.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.viewModelScope
import androidx.media3.common.Player
import androidx.media3.ui.PlayerView
import androidx.tv.material3.Button
import androidx.tv.material3.ListItem
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.OutlinedButton
import androidx.tv.material3.Text
import app.svala.core.Item
import app.svala.core.Playback
import app.svala.core.PlaybackPlan
import app.svala.core.PlaybackPlanRequest
import app.svala.core.Screen
import app.svala.core.SvalaApi
import app.svala.core.UpNext
import app.svala.core.clock
import app.svala.core.image
import app.svala.core.label
import app.svala.core.playingTitle
import kotlinx.coroutines.delay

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
        Text(item.playingTitle(), style = MaterialTheme.typography.headlineSmall)
        Button(onClick = { choose(item.userData.positionSeconds) }, modifier = Modifier.focusRequester(focus)) {
            Text("Resume from ${clock(item.userData.positionSeconds)}")
        }
        OutlinedButton(onClick = { choose(0.0) }) { Text("Start from the beginning") }
    }
}

@Composable
private fun VideoPlayer(api: SvalaApi, item: Item, initialPlan: PlaybackPlan, startAt: Double) {
    val app = LocalApp.current
    val context = LocalContext.current
    var upNext by remember { mutableStateOf<UpNext?>(null) }
    val pb = remember {
        Playback(context, api, item, initialPlan, startAt, app.capabilities, app.viewModelScope) {
            val nextPart = item.nextPartId
            val nextEpisode = item.nextEpisode
            when {
                // A film split over several files plays on into the next part.
                nextPart != null -> app.replace(Screen.Player(nextPart))
                nextEpisode != null -> upNext = UpNext(nextEpisode, item.seriesTitle, app.user?.autoplayNext ?: true)
                else -> app.back()
            }
        }
    }
    LaunchedEffect(upNext) {
        val u = upNext ?: return@LaunchedEffect
        u.countdown { app.replace(Screen.Player(u.episode.id)) }
    }
    val player = pb.player
    var overlay by remember { mutableStateOf(true) }
    var menu by remember { mutableStateOf(false) }
    var seekTarget by remember { mutableStateOf<Double?>(null) }
    var poke by remember { mutableIntStateOf(0) } // restarts the overlay's hide timer
    val focus = remember { FocusRequester() }
    val plan = pb.plan
    val duration = pb.duration
    val position = pb.position
    val playing = pb.playing

    DisposableEffect(Unit) {
        pb.start()
        onDispose { pb.release() }
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
    LaunchedEffect(Unit) { pb.run() }
    // Seeks gather while the arrows are pressed, then happen at once.
    LaunchedEffect(seekTarget) {
        val t = seekTarget ?: return@LaunchedEffect
        delay(700)
        pb.seekTo(t)
        seekTarget = null
    }
    LaunchedEffect(overlay, playing, poke, menu) {
        if (overlay && playing && !menu) {
            delay(4000)
            overlay = false
        }
    }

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
                if (menu || upNext != null || e.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                val fast = e.nativeKeyEvent.repeatCount > 4
                when (e.key) {
                    Key.DirectionLeft -> nudge(if (fast) -30.0 else -10.0)
                    Key.DirectionRight -> nudge(if (fast) 30.0 else 10.0)
                    Key.MediaRewind -> nudge(-30.0)
                    Key.MediaFastForward -> nudge(30.0)
                    Key.DirectionCenter, Key.Enter, Key.MediaPlayPause, Key.Spacebar -> {
                        pb.togglePlay()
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
        pb.error?.let {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Text("Playback failed: $it", color = Bad, modifier = Modifier.background(Color(0xCC000000)).padding(20.dp))
            }
        }
        if (pb.waitingForSubtitles) {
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
                Text(item.playingTitle(), style = MaterialTheme.typography.titleLarge)
                val shown = seekTarget ?: position
                Progress(if (duration > 0) (shown / duration).toFloat() else 0f)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        (if (!playing && seekTarget == null) "⏸  " else "") + clock(shown) + (seekTarget?.let { "  (${if (it >= position) "+" else "−"}${clock(kotlin.math.abs(it - position))})" } ?: ""),
                    )
                    Spacer(Modifier.weight(1f))
                    Text("${plan.mode.label} · ◀ ▶ seek · OK pause · ▼ ${if (item.versions.size > 1) "version, " else ""}audio & subtitles", color = Dim)
                    Spacer(Modifier.width(24.dp))
                    Text(clock(duration))
                }
            }
        }
        upNext?.let { u ->
            UpNextCard(
                u,
                image = api.image(u.episode.images.thumb ?: item.seriesImages?.backdrop, 480),
                onPlay = { u.cancel(); app.replace(Screen.Player(u.episode.id)) },
                onClose = { app.back() },
                modifier = Modifier.align(Alignment.BottomEnd),
            )
        }
        if (menu) {
            TrackMenu(
                item = item,
                onVersion = { menu = false; app.replace(Screen.Player(it)) },
                plan = plan,
                subtitle = pb.subtitle,
                onAudio = { pb.selectAudio(it); menu = false },
                onSubtitle = { pb.selectSubtitle(it); menu = false },
                onClose = { menu = false; focus.requestFocus() },
            )
        }
    }
}

@Composable
private fun TrackMenu(
    item: Item,
    onVersion: (Long) -> Unit,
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
            // Several copies of the title (e.g. 4K and 1080p): switching starts that one instead.
            if (item.versions.size > 1) {
                item { Text("Version", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(vertical = 8.dp)) }
                items(item.versions, key = { "v${it.id}" }) { v ->
                    ListItem(
                        selected = v.id == item.id,
                        onClick = { if (v.id != item.id) onVersion(v.id) else onClose() },
                        headlineContent = { Text(v.label) },
                        supportingContent = { Text(v.fileName, maxLines = 1) },
                    )
                }
                item { Spacer(Modifier.height(8.dp)) }
            }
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

/** At the end of an episode: the next one, with "Play now" focused so OK plays it at once. */
@Composable
private fun UpNextCard(u: UpNext, image: String?, onPlay: () -> Unit, onClose: () -> Unit, modifier: Modifier) {
    val play = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { play.requestFocus() } }
    Row(
        modifier
            .padding(48.dp)
            .width(620.dp)
            .background(Background.copy(alpha = 0.95f), RoundedCornerShape(16.dp))
            .padding(20.dp),
        horizontalArrangement = Arrangement.spacedBy(20.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Art(image, "", Modifier.width(220.dp).aspectRatio(16f / 9f).clip(RoundedCornerShape(10.dp)))
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(u.secondsLeft?.let { "Up next in $it s" } ?: "Up next", color = Dim)
            Text(u.label, style = MaterialTheme.typography.titleMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Button(onClick = onPlay, modifier = Modifier.focusRequester(play)) { Text("Play now") }
                if (u.secondsLeft != null) {
                    OutlinedButton(onClick = { u.cancel() }) { Text("Cancel") }
                } else {
                    OutlinedButton(onClick = onClose) { Text("Close") }
                }
            }
        }
    }
}
