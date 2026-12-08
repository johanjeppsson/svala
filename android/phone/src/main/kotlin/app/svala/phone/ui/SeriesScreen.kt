package app.svala.phone.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.viewModelScope
import app.svala.core.Item
import app.svala.core.Screen
import app.svala.core.SvalaApi
import app.svala.core.clock
import app.svala.core.epCode
import app.svala.core.episodeLabel
import app.svala.core.genresAndRating
import app.svala.core.image
import app.svala.core.upNext
import app.svala.core.watchedFraction
import kotlinx.coroutines.launch

/** A series: what to watch next, seasons and episodes. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun SeriesScreen(id: Long) {
    val app = LocalApp.current
    val api = app.api ?: return
    val catalog = app.catalog ?: return
    LaunchedEffect(id) { catalog.refreshSeries(id) }
    val content = catalog.series[id]
    if (content == null) {
        catalog.seriesError[id]?.let { Message("Can't load the series: $it", Bad) }
        return
    }
    val s = content.series
    val episodes = content.episodes
    val next = episodes.upNext()
    val seasons = episodes.map { it.seasonNumber ?: 0 }.distinct()
    val allWatched = episodes.isNotEmpty() && episodes.all { it.userData.played }
    var menuFor by remember { mutableStateOf<Item?>(null) }
    fun mark(ids: Set<Long>, played: Boolean, call: suspend (SvalaApi) -> Unit) {
        catalog.markEpisodes(id, ids, played)
        app.viewModelScope.launch {
            runCatching { call(api) }
            catalog.refreshSeries(id)
        }
    }
    menuFor?.let { e ->
        ActionSheet(
            e.episodeLabel(),
            listOf(
                if (e.userData.played) "Mark as unwatched" to { menuFor = null; mark(setOf(e.id), false) { it.markUnplayed(e.id) } }
                else "Mark as watched" to { menuFor = null; mark(setOf(e.id), true) { it.markPlayed(e.id) } },
            ),
            onDismiss = { menuFor = null },
        )
    }
    var season by rememberSaveable { mutableLongStateOf(next?.seasonNumber ?: seasons.firstOrNull() ?: 0) }
    val shown = episodes.filter { (it.seasonNumber ?: 0) == season }
    val listState = rememberLazyListState()

    LazyColumn(state = listState, modifier = Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 32.dp + navBar())) {
        item(key = "header") {
            Box(Modifier.fillMaxWidth().aspectRatio(16f / 9f)) {
                Art(api.image(s.images.backdrop, 1080), "", Modifier.fillMaxSize())
                Box(Modifier.fillMaxSize().background(Brush.verticalGradient(0f to Background.copy(alpha = 0.3f), 1f to Background)))
                IconButton(onClick = { app.back() }, modifier = Modifier.statusBarsPadding().padding(4.dp)) { Text("←", fontSize = 22.sp) }
            }
            Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(s.title, style = MaterialTheme.typography.headlineMedium)
                Text(
                    listOfNotNull(
                        s.year?.toString(),
                        genresAndRating(s.genres, s.rating, s.ageRating).ifEmpty { null },
                        "${s.episodeCount} episodes",
                        if (s.playedEpisodeCount > 0) "${s.playedEpisodeCount} watched" else null,
                    ).joinToString(" · "),
                    color = Dim,
                    fontSize = 13.sp,
                )
                if (next != null) {
                    val resuming = next.userData.positionSeconds > 0 && !next.userData.played
                    Button(onClick = { app.push(Screen.Player(next.id)) }, modifier = Modifier.fillMaxWidth()) {
                        Text("${if (resuming) "Resume" else "Play"} ${epCode(next.seasonNumber, next.episodeNumber)}")
                    }
                }
                OutlinedButton(
                    onClick = {
                        val all = episodes.map { it.id }.toSet()
                        if (allWatched) mark(all, false) { it.markSeriesUnplayed(id) } else mark(all, true) { it.markSeriesPlayed(id) }
                    },
                    modifier = Modifier.fillMaxWidth(),
                ) { Text(if (allWatched) "Mark all unwatched" else "Mark all watched") }
                s.overview?.let { Text(it, color = TextColor, fontSize = 14.sp) }
                if (seasons.size > 1) {
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        items(seasons, key = { it }) { n ->
                            FilterChip(selected = n == season, onClick = { season = n }, label = { Text(if (n == 0L) "Specials" else "Season $n") })
                        }
                    }
                }
            }
        }
        items(shown, key = { it.id }) { e ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .combinedClickable(onClick = { app.push(Screen.Player(e.id)) }, onLongClick = { menuFor = e })
                    .padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.width(150.dp).aspectRatio(16f / 9f).clip(CardShape)) {
                    Art(api.image(e.images.thumb ?: s.images.backdrop, 320), "", Modifier.fillMaxSize())
                    e.watchedFraction?.takeIf { it > 0f && !e.userData.played }?.let { Progress(it, Modifier.align(Alignment.BottomCenter)) }
                }
                Column(Modifier.weight(1f)) {
                    Text(e.episodeLabel(), maxLines = 2, overflow = TextOverflow.Ellipsis, fontSize = 14.sp)
                    Text(
                        listOfNotNull(e.durationSeconds?.let { clock(it) }, if (e.userData.played) "Watched" else null).joinToString(" · "),
                        color = Dim,
                        fontSize = 12.sp,
                    )
                }
            }
        }
        item(key = "end") { Box(Modifier.height(8.dp)) }
    }
}
