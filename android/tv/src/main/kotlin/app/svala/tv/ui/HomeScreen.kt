package app.svala.tv.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Tab
import androidx.tv.material3.TabRow
import androidx.tv.material3.Text
import app.svala.core.Item
import app.svala.core.ItemKind
import app.svala.core.Library
import app.svala.core.LibraryKind
import app.svala.core.Series
import app.svala.core.SvalaApi
import app.svala.tv.Screen
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope

private data class Shelf(val library: Library, val series: List<Series>, val movies: List<Item>)

private data class HomeData(val cont: List<Item>, val next: List<Item>, val shelves: List<Shelf>)

@Composable
fun HomeScreen() {
    val app = LocalApp.current
    val api = app.api ?: return
    var libraries by remember { mutableStateOf<List<Library>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(api) {
        try {
            libraries = api.libraries().items
        } catch (e: Exception) {
            error = e.message
        }
    }
    val libs = libraries.orEmpty()
    // Home, each library, then the profile.
    val tabs = listOf("Home") + libs.map { it.name } + listOf(app.user?.name ?: "Profile")
    val selected = app.homeTab.coerceIn(0, tabs.lastIndex)

    Column(Modifier.fillMaxSize()) {
        Row(Modifier.padding(start = 48.dp, top = 24.dp, end = 48.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Svala", style = MaterialTheme.typography.headlineSmall, color = Accent)
            Spacer(Modifier.width(32.dp))
            TabRow(selectedTabIndex = selected) {
                tabs.forEachIndexed { i, label ->
                    Tab(selected = i == selected, onFocus = { app.homeTab = i }) {
                        Text(label, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
                    }
                }
            }
        }
        error?.let { Text("Can't reach the server: $it", modifier = Modifier.padding(48.dp)) }
        Box(Modifier.fillMaxSize()) {
            when {
                libraries == null -> {}
                selected == 0 -> HomeRows(api, libs)
                selected <= libs.size -> LibraryGrid(api, libs[selected - 1])
                else -> ProfileTab()
            }
        }
    }
}

@Composable
private fun HomeRows(api: SvalaApi, libs: List<Library>) {
    val app = LocalApp.current
    var data by remember { mutableStateOf<HomeData?>(null) }
    LaunchedEffect(api, libs) {
        data = runCatching {
            coroutineScope {
                val cont = async { api.continueWatching().items }
                val next = async { api.nextUp().items }
                val shelves = libs.map { l ->
                    async {
                        Shelf(
                            l,
                            if (l.kind == LibraryKind.Movies) emptyList() else api.series(l.id, limit = 24).items,
                            if (l.kind == LibraryKind.Tv) emptyList() else api.movies(l.id, limit = 24).items,
                        )
                    }
                }
                HomeData(cont.await(), next.await(), shelves.map { it.await() })
            }
        }.getOrNull()
    }
    val d = data ?: return
    LazyColumn(
        contentPadding = PaddingValues(start = 48.dp, end = 48.dp, top = 16.dp, bottom = 48.dp),
        verticalArrangement = Arrangement.spacedBy(28.dp),
    ) {
        if (d.cont.isNotEmpty()) item { ItemRow("Continue watching", api, d.cont) { app.push(Screen.Player(it.id)) } }
        if (d.next.isNotEmpty()) item { ItemRow("Next up", api, d.next) { app.push(Screen.Player(it.id)) } }
        items(d.shelves.filter { it.series.isNotEmpty() || it.movies.isNotEmpty() }, key = { it.library.id }) { sh ->
            Column {
                RowTitle(sh.library.name)
                LazyRow(horizontalArrangement = Arrangement.spacedBy(18.dp), contentPadding = PaddingValues(vertical = 8.dp)) {
                    items(sh.series, key = { "s${it.id}" }) { s -> SeriesPoster(api, s) }
                    items(sh.movies, key = { "m${it.id}" }) { m -> MoviePoster(api, m) }
                }
            }
        }
        if (d.shelves.all { it.series.isEmpty() && it.movies.isEmpty() } && d.cont.isEmpty()) {
            item { Text("Nothing here yet. Add a library in the web app under Admin → Libraries.", color = Dim) }
        }
    }
}

@Composable
private fun RowTitle(title: String) =
    Text(title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(bottom = 6.dp))

/** Things to watch now: wide cards with progress. */
@Composable
private fun ItemRow(title: String, api: SvalaApi, items: List<Item>, onClick: (Item) -> Unit) {
    Column {
        RowTitle(title)
        LazyRow(horizontalArrangement = Arrangement.spacedBy(18.dp), contentPadding = PaddingValues(vertical = 8.dp)) {
            items(items, key = { it.id }) { i ->
                val img = i.images.thumb ?: i.images.backdrop ?: i.seriesImages?.backdrop ?: i.seriesImages?.thumb
                val left = i.durationSeconds?.let { d -> d - i.userData.positionSeconds }
                WideCard(
                    image = api.image(img, 520),
                    title = if (i.kind == ItemKind.Episode) i.seriesTitle ?: i.title else i.title,
                    subtitle = listOfNotNull(
                        if (i.kind == ItemKind.Episode) "${epCode(i.seasonNumber, i.episodeNumber)} · ${i.title}" else i.year?.toString(),
                        if (i.userData.positionSeconds > 0 && left != null) "${clock(left)} left" else null,
                    ).joinToString(" · "),
                    progress = i.durationSeconds?.let { (i.userData.positionSeconds / it).toFloat() },
                    onClick = { onClick(i) },
                )
            }
        }
    }
}

@Composable
private fun SeriesPoster(api: SvalaApi, s: Series) {
    val app = LocalApp.current
    PosterCard(
        image = api.image(s.images.poster, 300),
        title = s.title,
        subtitle = listOfNotNull(
            s.year?.toString(),
            if (s.playedEpisodeCount > 0) "${s.playedEpisodeCount}/${s.episodeCount} watched"
            else if (s.episodeCount == 1L) "1 episode" else "${s.episodeCount} episodes",
        ).joinToString(" · "),
        watched = s.episodeCount > 0 && s.playedEpisodeCount == s.episodeCount,
        onClick = { app.push(Screen.Series(s.id)) },
    )
}

@Composable
private fun MoviePoster(api: SvalaApi, m: Item) {
    val app = LocalApp.current
    PosterCard(
        image = api.image(m.images.poster, 300),
        title = m.title,
        subtitle = listOfNotNull(m.year?.toString(), m.durationSeconds?.let { clock(it) }).joinToString(" · "),
        progress = m.durationSeconds?.let { (m.userData.positionSeconds / it).toFloat() },
        watched = m.userData.played,
        onClick = { app.push(Screen.Player(m.id)) },
    )
}

@Composable
private fun LibraryGrid(api: SvalaApi, lib: Library) {
    var series by remember(lib.id) { mutableStateOf<List<Series>>(emptyList()) }
    var movies by remember(lib.id) { mutableStateOf<List<Item>>(emptyList()) }
    var loaded by remember(lib.id) { mutableStateOf(false) }
    LaunchedEffect(lib.id) {
        runCatching {
            coroutineScope {
                val s = async { if (lib.kind == LibraryKind.Movies) emptyList() else api.series(lib.id).items }
                val m = async { if (lib.kind == LibraryKind.Tv) emptyList() else api.movies(lib.id).items }
                series = s.await()
                movies = m.await()
            }
        }
        loaded = true
    }
    if (loaded && series.isEmpty() && movies.isEmpty()) {
        Text("Nothing in ${lib.name} yet.", color = Dim, modifier = Modifier.padding(48.dp))
        return
    }
    LazyVerticalGrid(
        columns = GridCells.Adaptive(150.dp),
        contentPadding = PaddingValues(start = 48.dp, end = 48.dp, top = 24.dp, bottom = 48.dp),
        horizontalArrangement = Arrangement.spacedBy(20.dp),
        verticalArrangement = Arrangement.spacedBy(28.dp),
    ) {
        items(series, key = { "s${it.id}" }) { SeriesPoster(api, it) }
        items(movies, key = { "m${it.id}" }) { MoviePoster(api, it) }
    }
}

@Composable
private fun ProfileTab() {
    val app = LocalApp.current
    Column(Modifier.padding(48.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        app.user?.let { Row(verticalAlignment = Alignment.CenterVertically) {
            Avatar(it.name, it.avatarColor, 56.dp)
            Spacer(Modifier.width(16.dp))
            Text(it.name, style = MaterialTheme.typography.headlineSmall)
        } }
        Text("Server: ${app.savedServer}", color = Dim)
        androidx.tv.material3.Button(onClick = { app.switchProfile() }) { Text("Switch profile") }
    }
}
