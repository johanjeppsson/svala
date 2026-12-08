package app.svala.phone.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.viewModelScope
import androidx.media3.ui.PlayerView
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

/** Plays an item: asks where to start, then plays with touch controls. */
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
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        when {
            error != null -> Message("Can't play this: $error", Bad)
            i == null || p == null -> Message("Loading…")
            startAt == null -> ResumePrompt(i) { startAt = it }
            else -> VideoPlayer(api, i, p, startAt!!)
        }
    }
}

@Composable
private fun ResumePrompt(item: Item, choose: (Double) -> Unit) {
    Column(
        Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(item.playingTitle(), style = MaterialTheme.typography.titleLarge)
        Button(onClick = { choose(item.userData.positionSeconds) }) { Text("Resume from ${clock(item.userData.positionSeconds)}") }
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
    // Playing on (e.g. back into the credits) puts the offer away.
    LaunchedEffect(pb.playing) { if (pb.playing) upNext = null }
    var controls by remember { mutableStateOf(true) }
    var tracks by remember { mutableStateOf(false) }
    // While dragging the seek bar: where it's being dragged to.
    var dragging by remember { mutableStateOf<Double?>(null) }
    var poke by remember { mutableIntStateOf(0) } // restarts the controls' hide timer
    val duration = pb.duration

    DisposableEffect(Unit) {
        pb.start()
        onDispose { pb.release() }
    }
    // Leaving the app pauses; coming back leaves it paused.
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle) {
        val o = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_STOP) pb.player.pause() }
        lifecycle.addObserver(o)
        onDispose { lifecycle.removeObserver(o) }
    }
    LaunchedEffect(Unit) { pb.run() }
    LaunchedEffect(controls, pb.playing, poke, tracks, dragging) {
        if (controls && pb.playing && !tracks && dragging == null) {
            delay(4000)
            controls = false
        }
    }
    fun touch() { controls = true; poke++ }

    Box(
        Modifier.fillMaxSize().clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {
            controls = !controls
            poke++
        },
    ) {
        AndroidView(
            factory = { PlayerView(it).apply { useController = false; keepScreenOn = true; player = pb.player } },
            modifier = Modifier.fillMaxSize(),
        )
        pb.error?.let {
            Text("Playback failed: $it", color = Bad, modifier = Modifier.align(Alignment.Center).background(Color(0xCC000000)).padding(16.dp))
        }
        if (pb.waitingForSubtitles) {
            Text(
                "Extracting subtitles from the file… (first time only, can take ~30 s)",
                color = Dim,
                fontSize = 12.sp,
                modifier = Modifier.align(Alignment.TopCenter).padding(top = 56.dp).background(Color(0xCC000000)).padding(horizontal = 12.dp, vertical = 8.dp),
            )
        }
        if (controls) {
            Box(Modifier.fillMaxSize().background(Color(0x66000000)))
            Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = { app.back() }) { Text("←", fontSize = 22.sp) }
                Text(item.playingTitle(), maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                TextButton(onClick = { tracks = true }) { Text(if (item.versions.size > 1) "Version, audio & subtitles" else "Audio & subtitles") }
            }
            Row(Modifier.align(Alignment.Center), horizontalArrangement = Arrangement.spacedBy(28.dp), verticalAlignment = Alignment.CenterVertically) {
                FilledTonalButton(onClick = { pb.seekTo(pb.position - 10); touch() }, modifier = Modifier.size(64.dp), contentPadding = PaddingValues(0.dp)) { Text("−10", fontSize = 14.sp) }
                Button(onClick = { pb.togglePlay(); touch() }, modifier = Modifier.size(80.dp), contentPadding = PaddingValues(0.dp)) { Text(if (pb.playing) "❚❚" else "▶", fontSize = 24.sp) }
                FilledTonalButton(onClick = { pb.seekTo(pb.position + 10); touch() }, modifier = Modifier.size(64.dp), contentPadding = PaddingValues(0.dp)) { Text("+10", fontSize = 14.sp) }
            }
            Column(
                Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .background(Brush.verticalGradient(listOf(Color.Transparent, Color(0xCC000000))))
                    .navigationBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 8.dp),
            ) {
                val shown = dragging ?: pb.position
                Slider(
                    value = if (duration > 0) (shown / duration).toFloat().coerceIn(0f, 1f) else 0f,
                    onValueChange = { dragging = it * duration; poke++ },
                    onValueChangeFinished = { dragging?.let { pb.seekTo(it) }; dragging = null },
                    colors = SliderDefaults.colors(thumbColor = Accent, activeTrackColor = Accent, inactiveTrackColor = Line),
                )
                Row {
                    Text(clock(shown), fontSize = 12.sp)
                    Spacer(Modifier.weight(1f))
                    Text(pb.plan.mode.label, color = Dim, fontSize = 12.sp)
                    Spacer(Modifier.width(16.dp))
                    Text(clock(duration), fontSize = 12.sp)
                }
            }
        }
        upNext?.let { u ->
            Row(
                Modifier
                    .align(Alignment.BottomEnd)
                    .navigationBarsPadding()
                    .padding(24.dp)
                    .widthIn(max = 460.dp)
                    .background(Panel, RoundedCornerShape(12.dp))
                    .padding(12.dp),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Art(
                    api.image(u.episode.images.thumb ?: item.seriesImages?.backdrop, 400),
                    "",
                    Modifier.width(150.dp).aspectRatio(16f / 9f).clip(RoundedCornerShape(8.dp)),
                )
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(u.secondsLeft?.let { "Up next in $it s" } ?: "Up next", color = Dim, fontSize = 12.sp)
                    Text(u.label, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(onClick = { u.cancel(); app.replace(Screen.Player(u.episode.id)) }) { Text("Play now") }
                        if (u.secondsLeft != null) {
                            TextButton(onClick = { u.cancel() }) { Text("Cancel") }
                        } else {
                            TextButton(onClick = { app.back() }) { Text("Close") }
                        }
                    }
                }
            }
        }
        if (tracks) {
            TrackSheet(pb, item, onVersion = { app.replace(Screen.Player(it)) }, onClose = { tracks = false; touch() })
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TrackSheet(pb: Playback, item: Item, onVersion: (Long) -> Unit, onClose: () -> Unit) {
    val plan = pb.plan
    ModalBottomSheet(onDismissRequest = onClose, containerColor = Panel) {
        LazyColumn(Modifier.fillMaxWidth().navigationBarsPadding().padding(bottom = 16.dp)) {
            // Several copies of the title (e.g. 4K and 1080p): switching starts that one instead.
            if (item.versions.size > 1) {
                item { Text("Version", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(16.dp)) }
                items(item.versions, key = { "v${it.id}" }) { v ->
                    Choice(v.label, v.fileName, v.id == item.id, true) { if (v.id != item.id) onVersion(v.id) else onClose() }
                }
            }
            item { Text("Audio", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(16.dp)) }
            items(plan.audioStreams, key = { "a${it.index}" }) { a ->
                Choice(a.label, null, a.selected, true) { pb.selectAudio(a.index); onClose() }
            }
            item { Text("Subtitles", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(16.dp)) }
            item { Choice("Off", null, pb.subtitle == null, true) { pb.selectSubtitle(null); onClose() } }
            items(plan.subtitles, key = { "s${it.id}" }) { s ->
                Choice(s.label, s.unavailableReason, s.id == pb.subtitle, s.url != null) { pb.selectSubtitle(s.id); onClose() }
            }
        }
    }
}

@Composable
private fun Choice(label: String, note: String?, selected: Boolean, enabled: Boolean, onClick: () -> Unit) =
    ListItem(
        headlineContent = { Text((if (selected) "✓  " else "") + label, color = if (enabled) TextColor else Dim) },
        supportingContent = note?.let { { Text(it, color = Dim) } },
        colors = ListItemDefaults.colors(containerColor = Panel),
        modifier = if (enabled) Modifier.clickable(onClick = onClick) else Modifier,
    )
