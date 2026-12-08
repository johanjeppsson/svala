package app.svala.tv.ui

import app.svala.core.image
import app.svala.core.upNext
import app.svala.core.watchedFraction
import app.svala.core.episodeLabel

import app.svala.core.clock
import app.svala.core.epCode
import app.svala.core.episodeName

import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.viewModelScope
import androidx.tv.material3.OutlinedButton
import app.svala.core.Item
import app.svala.core.genresAndRating
import app.svala.core.SvalaApi
import kotlinx.coroutines.launch
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRestorer
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.tv.material3.Button
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Tab
import androidx.tv.material3.TabRow
import androidx.tv.material3.Text
import app.svala.core.Screen

/** A series: what to watch next, seasons and episodes. */
@Composable
fun SeriesScreen(id: Long) {
    val app = LocalApp.current
    val api = app.api ?: return
    val catalog = app.catalog ?: return
    // Coming back from the player: focus the episode that was played, not Play.
    val returning = remember { app.focusKey != null }
    LaunchedEffect(id) { catalog.refreshSeries(id) }
    val content = catalog.series[id]
    if (content == null) {
        catalog.seriesError[id]?.let { Text("Can't load the series: $it", modifier = Modifier.padding(48.dp)) }
        return
    }
    val s = content.series
    val episodes = content.episodes
    // Resume what's in progress, else the first unwatched episode.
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
        ActionMenu(
            e.episodeName() ?: "Episode ${e.episodeNumber ?: ""}",
            listOf(
                if (e.userData.played) "Mark as unwatched" to { menuFor = null; mark(setOf(e.id), false) { it.markUnplayed(e.id) } }
                else "Mark as watched" to { menuFor = null; mark(setOf(e.id), true) { it.markPlayed(e.id) } },
            ),
            onDismiss = { menuFor = null },
        )
    }
    var season by rememberSaveable { mutableLongStateOf(next?.seasonNumber ?: seasons.firstOrNull() ?: 0) }
    val play = remember { FocusRequester() }
    LaunchedEffect(Unit) { if (!returning && next != null) runCatching { play.requestFocus() } }
    RestoreFocus("play", play)

    Box(Modifier.fillMaxSize()) {
        Art(api.image(s.images.backdrop, 1280), "", Modifier.fillMaxSize())
        Box(
            Modifier.fillMaxSize().background(
                Brush.verticalGradient(0f to Background.copy(alpha = 0.6f), 0.45f to Background.copy(alpha = 0.9f), 1f to Background),
            ),
        )
        Column(Modifier.fillMaxSize().padding(start = 48.dp, top = 40.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(s.title, style = MaterialTheme.typography.displaySmall)
            Text(
                listOfNotNull(
                    s.year?.toString(),
                    genresAndRating(s.genres, s.rating, s.ageRating).ifEmpty { null },
                    "${s.episodeCount} episodes",
                    if (s.playedEpisodeCount > 0) "${s.playedEpisodeCount} watched" else null,
                )
                    .joinToString(" · "),
                color = Dim,
            )
            s.overview?.let {
                Text(it, maxLines = 3, overflow = TextOverflow.Ellipsis, modifier = Modifier.width(760.dp), color = TextColor)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                if (next != null) {
                    val resuming = next.userData.positionSeconds > 0 && !next.userData.played
                    Button(onClick = { app.focusKey = "play"; app.push(Screen.Player(next.id)) }, modifier = Modifier.focusRequester(play)) {
                        Text("${if (resuming) "Resume" else "Play"} ${epCode(next.seasonNumber, next.episodeNumber)}")
                    }
                }
                OutlinedButton(onClick = {
                    val all = episodes.map { it.id }.toSet()
                    if (allWatched) mark(all, false) { it.markSeriesUnplayed(id) } else mark(all, true) { it.markSeriesPlayed(id) }
                }) { Text(if (allWatched) "Mark all unwatched" else "Mark all watched") }
            }
            if (seasons.size > 1) {
                // Up from the episodes lands on the chosen season, not whichever tab happens to be
                // straight above the focused episode.
                val chosenTab = remember { FocusRequester() }
                TabRow(
                    selectedTabIndex = seasons.indexOf(season).coerceAtLeast(0),
                    modifier = Modifier.focusRestorer(chosenTab),
                ) {
                    seasons.forEach { n ->
                        Tab(
                            selected = n == season,
                            onFocus = { season = n },
                            modifier = if (n == season) Modifier.focusRequester(chosenTab) else Modifier,
                        ) {
                            Text(if (n == 0L) "Specials" else "Season $n", modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp))
                        }
                    }
                }
            }
            val shown = episodes.filter { (it.seasonNumber ?: 0) == season }
            val listState = rememberLazyListState()
            LaunchedEffect(season) {
                val i = shown.indexOfFirst { it.id == next?.id }
                if (i > 0 && !returning) listState.scrollToItem(i)
            }
            LazyRow(
                state = listState,
                horizontalArrangement = Arrangement.spacedBy(18.dp),
                contentPadding = PaddingValues(end = 48.dp, top = 8.dp, bottom = 24.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                items(shown, key = { it.id }) { e ->
                    WideCard(
                        focusKey = "e${e.id}",
                        image = api.image(e.images.thumb ?: s.images.backdrop, 520),
                        title = e.episodeLabel(),
                        subtitle = e.durationSeconds?.let { clock(it) },
                        progress = e.watchedFraction,
                        watched = e.userData.played,
                        onClick = { app.push(Screen.Player(e.id)) },
                        onLongClick = { menuFor = e },
                    )
                }
            }
        }
    }
}
