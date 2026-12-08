package app.svala.tv.ui

import app.svala.core.Tokens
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
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Tab
import androidx.tv.material3.TabRow
import androidx.tv.material3.Text
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import app.svala.core.Item
import app.svala.core.ItemKind
import app.svala.core.Library
import app.svala.core.Series
import app.svala.core.SvalaApi
import app.svala.tv.Catalog
import app.svala.tv.Screen

@Composable
fun HomeScreen() {
    val app = LocalApp.current
    val api = app.api ?: return
    val catalog = app.catalog ?: return
    // Fresh rows each time Home shows (progress changes after watching); cached ones show meanwhile.
    LaunchedEffect(catalog) { catalog.refreshHome() }
    val libs = catalog.libraries.orEmpty()
    // Home, each library, then the profile.
    val tabs = listOf("Home") + libs.map { it.name } + listOf(app.user?.name ?: "Profile")
    val selected = app.homeTab.coerceIn(0, tabs.lastIndex)
    val homeTab = remember { FocusRequester() }
    // Back from a library goes to Home first; from Home it leaves the app.
    BackHandler(enabled = selected != 0) {
        app.homeTab = 0
        runCatching { homeTab.requestFocus() }
    }
    LaunchedEffect(Unit) { if (app.focusKey == null) runCatching { homeTab.requestFocus() } }

    Column(Modifier.fillMaxSize()) {
        Row(Modifier.padding(start = 48.dp, top = 24.dp, end = 48.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Svala", style = MaterialTheme.typography.headlineSmall, color = Accent)
            Spacer(Modifier.width(32.dp))
            TabRow(selectedTabIndex = selected) {
                tabs.forEachIndexed { i, label ->
                    Tab(
                        selected = i == selected,
                        onFocus = { app.homeTab = i },
                        modifier = if (i == 0) Modifier.focusRequester(homeTab) else Modifier,
                    ) {
                        Text(label, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
                    }
                }
            }
        }
        if (catalog.home == null) catalog.error?.let { Text("Can't reach the server: $it", modifier = Modifier.padding(48.dp)) }
        Box(Modifier.fillMaxSize()) {
            when {
                catalog.libraries == null -> {}
                selected == 0 -> HomeRows(api, catalog)
                selected <= libs.size -> LibraryGrid(api, catalog, libs[selected - 1])
                else -> ProfileTab()
            }
        }
    }
}

@Composable
private fun HomeRows(api: SvalaApi, catalog: Catalog) {
    val app = LocalApp.current
    val d = catalog.home ?: return
    LazyColumn(
        contentPadding = PaddingValues(start = 48.dp, end = 48.dp, top = 16.dp, bottom = 48.dp),
        verticalArrangement = Arrangement.spacedBy(28.dp),
    ) {
        if (d.cont.isNotEmpty()) item(key = "cont") { ItemRow("Continue watching", "c", api, d.cont) { app.push(Screen.Player(it.id)) } }
        if (d.next.isNotEmpty()) item(key = "next") { ItemRow("Next up", "n", api, d.next) { app.push(Screen.Player(it.id)) } }
        items(d.shelves.filter { it.series.isNotEmpty() || it.movies.isNotEmpty() }, key = { it.library.id }) { sh ->
            Column {
                RowTitle(sh.library.name)
                LazyRow(horizontalArrangement = Arrangement.spacedBy(18.dp), contentPadding = PaddingValues(vertical = 8.dp)) {
                    items(sh.series, key = { "s${it.id}" }) { s -> SeriesPoster(api, s, "h${sh.library.id}") }
                    items(sh.movies, key = { "m${it.id}" }) { m -> MoviePoster(api, m, "h${sh.library.id}") }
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
private fun ItemRow(title: String, row: String, api: SvalaApi, items: List<Item>, onClick: (Item) -> Unit) {
    Column {
        RowTitle(title)
        LazyRow(horizontalArrangement = Arrangement.spacedBy(18.dp), contentPadding = PaddingValues(vertical = 8.dp)) {
            items(items, key = { it.id }) { i ->
                val img = i.images.thumb ?: i.images.backdrop ?: i.seriesImages?.backdrop ?: i.seriesImages?.thumb
                val left = i.durationSeconds?.let { d -> d - i.userData.positionSeconds }
                WideCard(
                    focusKey = "$row${i.id}",
                    image = api.image(img, 520),
                    title = if (i.kind == ItemKind.Episode) i.seriesTitle ?: i.title else i.title,
                    subtitle = listOfNotNull(
                        if (i.kind == ItemKind.Episode) listOfNotNull(epCode(i.seasonNumber, i.episodeNumber), i.episodeName()).joinToString(" · ") else i.year?.toString(),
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
private fun SeriesPoster(api: SvalaApi, s: Series, place: String) {
    val app = LocalApp.current
    PosterCard(
        focusKey = "${place}s${s.id}",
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
private fun MoviePoster(api: SvalaApi, m: Item, place: String) {
    val app = LocalApp.current
    PosterCard(
        focusKey = "${place}m${m.id}",
        image = api.image(m.images.poster, 300),
        title = m.title,
        subtitle = listOfNotNull(m.year?.toString(), m.durationSeconds?.let { clock(it) }).joinToString(" · "),
        progress = m.durationSeconds?.let { (m.userData.positionSeconds / it).toFloat() },
        watched = m.userData.played,
        onClick = { app.push(Screen.Player(m.id)) },
    )
}

@Composable
private fun LibraryGrid(api: SvalaApi, catalog: Catalog, lib: Library) {
    LaunchedEffect(lib.id) { catalog.refreshLibrary(lib) }
    val content = catalog.libraryContent[lib.id] ?: return
    if (content.series.isEmpty() && content.movies.isEmpty()) {
        Text("Nothing in ${lib.name} yet.", color = Dim, modifier = Modifier.padding(48.dp))
        return
    }
    // One scroll position per library, kept while visiting a series or playing.
    val state = rememberSaveable(lib.id, saver = LazyGridState.Saver) { LazyGridState() }
    LazyVerticalGrid(
        columns = GridCells.Adaptive(Tokens.posterWidth.dp),
        state = state,
        contentPadding = PaddingValues(start = 48.dp, end = 48.dp, top = 24.dp, bottom = 48.dp),
        horizontalArrangement = Arrangement.spacedBy(20.dp),
        verticalArrangement = Arrangement.spacedBy(28.dp),
    ) {
        items(content.series, key = { "s${it.id}" }) { SeriesPoster(api, it, "l${lib.id}") }
        items(content.movies, key = { "m${it.id}" }) { MoviePoster(api, it, "l${lib.id}") }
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
