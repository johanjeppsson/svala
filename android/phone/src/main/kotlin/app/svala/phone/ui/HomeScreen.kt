package app.svala.phone.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewModelScope
import app.svala.core.Catalog
import app.svala.core.Device
import app.svala.core.HomeRow
import app.svala.core.HomeRowStyle
import app.svala.core.Item
import app.svala.core.Library
import app.svala.core.Screen
import app.svala.core.Series
import app.svala.core.SvalaApi
import app.svala.core.caption
import app.svala.core.cardCaption
import app.svala.core.cardTitle
import app.svala.core.image
import app.svala.core.posterCaption
import app.svala.core.watchedFraction
import app.svala.core.wideImage
import app.svala.core.Updater
import androidx.compose.foundation.background
import androidx.compose.material3.TextButton
import kotlinx.coroutines.launch

private val PosterWidth = 112.dp
private val WideWidth = 232.dp

/** Home, each library, and the profile: tabs along the top, as in the TV and web apps. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen() {
    val app = LocalApp.current
    val api = app.api ?: return
    val catalog = app.catalog ?: return
    LaunchedEffect(catalog) { catalog.refreshHome() }
    LaunchedEffect(api) { app.updater.check(api) }
    val libs = catalog.libraries.orEmpty()
    val tabs = listOf("Home") + libs.map { it.name } + listOf(app.user?.name ?: "Profile")
    val selected = app.homeTab.coerceIn(0, tabs.lastIndex)

    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        PrimaryScrollableTabRow(selectedTabIndex = selected, edgePadding = 12.dp, containerColor = Background) {
            tabs.forEachIndexed { i, t ->
                Tab(
                    selected = i == selected,
                    onClick = { app.homeTab = i },
                    text = { Text(t) },
                    selectedContentColor = TextColor,
                    unselectedContentColor = Dim,
                )
            }
        }
        UpdateBar(api)
        if (catalog.home == null) catalog.error?.let { Message("Can't reach the server: $it", Bad) }
        when {
            catalog.libraries == null -> {}
            selected == 0 -> HomeRows(api, catalog)
            selected <= libs.size -> LibraryGrid(api, catalog, libs[selected - 1])
            else -> ProfileTab()
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Refreshable(refresh: suspend () -> Unit, content: @Composable () -> Unit) {
    val scope = rememberCoroutineScope()
    var refreshing by remember { mutableStateOf(false) }
    PullToRefreshBox(
        isRefreshing = refreshing,
        onRefresh = { scope.launch { refreshing = true; refresh(); refreshing = false } },
        modifier = Modifier.fillMaxSize(),
    ) { content() }
}

@Composable
private fun HomeRows(api: SvalaApi, catalog: Catalog) {
    val app = LocalApp.current
    val d = catalog.home ?: return
    // Long-press on something in a row that allows it: what to do with it.
    var menu by remember { mutableStateOf<Pair<HomeRow, Item>?>(null) }
    menu?.let { (row, item) ->
        fun run(action: suspend (SvalaApi) -> Unit) {
            menu = null
            catalog.dropFromHome(row.id, item.id)
            app.viewModelScope.launch {
                runCatching { action(api) }
                catalog.refreshHome()
            }
        }
        ActionSheet(
            item.cardTitle(),
            listOf(
                "Remove from ${row.title}" to { run { it.hide(item.id) } },
                "Mark as watched" to { run { it.markPlayed(item.id) } },
            ),
            onDismiss = { menu = null },
        )
    }
    Refreshable({ catalog.refreshHome() }) {
        LazyColumn(
            contentPadding = PaddingValues(top = 12.dp, bottom = 32.dp + navBar()),
            verticalArrangement = Arrangement.spacedBy(20.dp),
            modifier = Modifier.fillMaxSize(),
        ) {
            // The server decides the rows; every client shows the same ones.
            items(d.rows, key = { it.id }) { row ->
                Column {
                    Text(row.title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(start = 16.dp, bottom = 8.dp))
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(12.dp), contentPadding = PaddingValues(horizontal = 16.dp)) {
                        items(row.entries, key = { e -> e.series?.let { "s${it.id}" } ?: "i${e.item?.id}" }) { e ->
                            val series = e.series
                            val item = e.item
                            when {
                                series != null -> SeriesPoster(api, series, PosterWidth)
                                item == null -> {}
                                row.style == HomeRowStyle.Poster -> MoviePoster(api, item, PosterWidth)
                                else -> WideCard(
                                    image = api.image(item.wideImage, 480),
                                    title = item.cardTitle(),
                                    caption = item.cardCaption(),
                                    progress = item.watchedFraction,
                                    width = WideWidth,
                                    onClick = { app.push(Screen.Player(item.id)) },
                                    onLongClick = if (row.canHide) ({ menu = row to item }) else null,
                                )
                            }
                        }
                    }
                }
            }
            if (d.rows.isEmpty()) {
                item { Text("Nothing here yet. Add a library in the web app under Admin → Libraries.", color = Dim, modifier = Modifier.padding(16.dp)) }
            }
        }
    }
}

@Composable
private fun SeriesPoster(api: SvalaApi, s: Series, width: androidx.compose.ui.unit.Dp? = null) {
    val app = LocalApp.current
    PosterCard(
        image = api.image(s.images.poster, 300),
        title = s.title,
        caption = s.caption(),
        watched = s.episodeCount > 0 && s.playedEpisodeCount == s.episodeCount,
        width = width,
        onClick = { app.push(Screen.Series(s.id)) },
    )
}

@Composable
private fun MoviePoster(api: SvalaApi, m: Item, width: androidx.compose.ui.unit.Dp? = null) {
    val app = LocalApp.current
    PosterCard(
        image = api.image(m.images.poster, 300),
        title = m.title,
        caption = m.posterCaption(),
        progress = m.watchedFraction,
        watched = m.userData.played,
        width = width,
        onClick = { app.push(Screen.Player(m.id)) },
    )
}

/** A library's posters, narrowed by title and genre (as on the web). */
@Composable
private fun LibraryGrid(api: SvalaApi, catalog: Catalog, lib: Library) {
    LaunchedEffect(lib.id) { catalog.refreshLibrary(lib) }
    val content = catalog.libraryContent[lib.id]
    if (content == null) {
        // Nothing saved for this library yet: say why it's empty instead of a blank page.
        catalog.error?.let { Message("Can't reach the server: $it", Bad) } ?: Message("Loading ${lib.name}…")
        return
    }
    if (content.series.isEmpty() && content.movies.isEmpty()) {
        Message("Nothing in ${lib.name} yet.")
        return
    }
    var filter by rememberSaveable(lib.id) { mutableStateOf("") }
    var genre by rememberSaveable(lib.id) { mutableStateOf<String?>(null) }
    val genres = remember(content, genre) { content.genres(genre) }
    val shown = content.filtered(filter, genre)
    val series = shown.series
    val movies = shown.movies
    // One scroll position per library, kept while visiting a series or playing.
    val state = rememberSaveable(lib.id, saver = LazyGridState.Saver) { LazyGridState() }
    Refreshable({ catalog.refreshLibrary(lib) }) {
        LazyVerticalGrid(
            columns = GridCells.Adaptive(PosterWidth),
            state = state,
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 32.dp + navBar()),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalArrangement = Arrangement.spacedBy(18.dp),
            modifier = Modifier.fillMaxSize(),
        ) {
            item(span = { GridItemSpan(maxLineSpan) }, key = "filter") {
                OutlinedTextField(
                    value = filter,
                    onValueChange = { filter = it },
                    singleLine = true,
                    placeholder = { Text("Filter…") },
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            if (genres.size > 1) {
                item(span = { GridItemSpan(maxLineSpan) }, key = "genres") {
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        item { FilterChip(selected = genre == null, onClick = { genre = null }, label = { Text("All") }) }
                        items(genres, key = { it }) { g ->
                            FilterChip(selected = genre == g, onClick = { genre = if (genre == g) null else g }, label = { Text(g) })
                        }
                    }
                }
            }
            if (series.isEmpty() && movies.isEmpty()) {
                item(span = { GridItemSpan(maxLineSpan) }, key = "none") { Text("Nothing matches.", color = Dim, modifier = Modifier.padding(8.dp)) }
            }
            items(series, key = { "s${it.id}" }) { SeriesPoster(api, it) }
            items(movies, key = { "m${it.id}" }) { MoviePoster(api, it) }
        }
    }
}

@Composable
private fun ProfileTab() {
    val app = LocalApp.current
    LazyColumn(contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 16.dp + navBar()), verticalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.fillMaxSize()) {
        item {
            app.user?.let {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Avatar(it.name, it.avatarColor, 56.dp)
                    Spacer(Modifier.width(16.dp))
                    Text(it.name, style = MaterialTheme.typography.headlineSmall)
                }
            }
        }
        item { Text("Server: ${app.savedServer}", color = Dim) }
        item {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedButton(onClick = { app.switchProfile() }) { Text("Switch profile") }
                OutlinedButton(onClick = { app.changeServer() }) { Text("Change server") }
            }
        }
        item { Devices() }
    }
}

/** Where this profile is signed in; other devices can be signed out from here. */
@Composable
private fun Devices() {
    val app = LocalApp.current
    val api = app.api ?: return
    var devices by remember { mutableStateOf<List<Device>?>(null) }
    var signingOut by remember { mutableStateOf<Device?>(null) }
    suspend fun load() { devices = runCatching { api.myDevices().items }.getOrNull() ?: devices }
    LaunchedEffect(Unit) { load() }
    fun name(d: Device) = d.deviceName ?: d.client ?: "Unknown device"
    signingOut?.let { d ->
        ActionSheet(name(d), listOf("Sign out" to {
            signingOut = null
            devices = devices?.filter { it.id != d.id }
            app.viewModelScope.launch { runCatching { api.signOutDevice(d.id) }; load() }
        }), onDismiss = { signingOut = null })
    }
    val list = devices ?: return
    Column {
        Text("Signed in on", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = 16.dp, bottom = 4.dp))
        list.forEach { d ->
            ListItem(
                headlineContent = { Text(name(d)) },
                supportingContent = {
                    Text(
                        when {
                            d.current -> "This device"
                            d.nowPlaying != null -> "Watching ${d.nowPlaying}"
                            else -> "Last used ${d.lastSeenAt.take(10)}"
                        },
                        color = Dim,
                    )
                },
                colors = ListItemDefaults.colors(containerColor = Background),
                modifier = if (d.current) Modifier else Modifier.clickable { signingOut = d },
            )
        }
    }
}

/** A newer version of the app on the server: offer it, and show how installing it goes. */
@Composable
private fun UpdateBar(api: SvalaApi) {
    val app = LocalApp.current
    val u = app.updater
    val next = u.available ?: return
    // Coming back from Android's "allow installs" page: start the update right away.
    var askedForPermission by remember { mutableStateOf(false) }
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle, askedForPermission) {
        if (!askedForPermission) return@LaunchedEffect
        lifecycle.currentStateFlow.collect {
            if (it == androidx.lifecycle.Lifecycle.State.RESUMED && u.canInstall()) {
                askedForPermission = false
                u.install(api)
            }
        }
    }
    Row(
        Modifier.fillMaxWidth().background(Panel).padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            when (val s = u.state) {
                is Updater.State.Downloading -> "Downloading Svala ${next.versionName}… ${(s.fraction * 100).toInt()} %"
                Updater.State.Installing -> "Installing Svala ${next.versionName}…"
                is Updater.State.Failed -> "Couldn't update: ${s.message}"
                Updater.State.Idle -> if (askedForPermission) "Allow Svala to install apps, then come back here." else "Svala ${next.versionName} is available."
            },
            color = if (u.state is Updater.State.Failed) Bad else TextColor,
            modifier = Modifier.weight(1f),
        )
        if (u.state is Updater.State.Idle || u.state is Updater.State.Failed) {
            TextButton(onClick = {
                if (u.canInstall()) {
                    app.viewModelScope.launch { u.install(api) }
                } else {
                    askedForPermission = true
                    u.openInstallSettings()
                }
            }) { Text("Update") }
        }
    }
}
