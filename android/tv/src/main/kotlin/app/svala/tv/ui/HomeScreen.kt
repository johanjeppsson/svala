package app.svala.tv.ui

import app.svala.core.image
import app.svala.core.watchedFraction
import app.svala.core.caption
import app.svala.core.posterCaption
import app.svala.core.cardTitle
import app.svala.core.cardCaption
import app.svala.core.wideImage

import app.svala.core.clock
import app.svala.core.epCode
import app.svala.core.episodeName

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
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.input.ImeAction
import androidx.tv.material3.FilterChip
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
import androidx.compose.ui.focus.focusRestorer
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.viewModelScope
import app.svala.core.Device
import app.svala.core.HomeRow
import kotlinx.coroutines.launch
import app.svala.core.HomeRowStyle
import app.svala.core.Item
import app.svala.core.ItemKind
import app.svala.core.Library
import app.svala.core.Series
import app.svala.core.SvalaApi
import app.svala.core.Catalog
import app.svala.core.Screen
import app.svala.core.Updater

@Composable
fun HomeScreen() {
    val app = LocalApp.current
    val api = app.api ?: return
    val catalog = app.catalog ?: return
    // Fresh rows each time Home shows (progress changes after watching); cached ones show meanwhile.
    LaunchedEffect(catalog) { catalog.refreshHome() }
    LaunchedEffect(api) { app.updater.check(api) }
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
        UpdateBar(api)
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
    // Long-press on something in a row that allows it: what to do with it.
    var menu by remember { mutableStateOf<Pair<HomeRow, Item>?>(null) }
    menu?.let { (row, item) ->
        ItemMenu(row, item, onDismiss = { menu = null }) { action ->
            menu = null
            catalog.dropFromHome(row.id, item.id)
            app.viewModelScope.launch {
                runCatching { action(api) }
                catalog.refreshHome()
            }
        }
    }
    LazyColumn(
        contentPadding = PaddingValues(start = 48.dp, end = 48.dp, top = 16.dp, bottom = 48.dp),
        verticalArrangement = Arrangement.spacedBy(28.dp),
    ) {
        // The server decides the rows; every client shows the same ones.
        items(d.rows, key = { it.id }) { row ->
            Column {
                RowTitle(row.title)
                LazyRow(horizontalArrangement = Arrangement.spacedBy(18.dp), contentPadding = PaddingValues(vertical = 8.dp)) {
                    items(row.entries, key = { e -> e.series?.let { "s${it.id}" } ?: "i${e.item?.id}" }) { e ->
                        val series = e.series
                        val item = e.item
                        when {
                            series != null -> SeriesPoster(api, series, row.id)
                            item == null -> {}
                            row.style == HomeRowStyle.Poster -> MoviePoster(api, item, row.id)
                            else -> WideItem(
                                api, item, row.id,
                                onLongClick = if (row.canHide) ({ menu = row to item }) else null,
                            ) { app.push(Screen.Player(item.id)) }
                        }
                    }
                }
            }
        }
        if (d.rows.isEmpty()) {
            item { Text("Nothing here yet. Add a library in the web app under Admin → Libraries.", color = Dim) }
        }
    }
}

@Composable
private fun RowTitle(title: String) =
    Text(title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(bottom = 6.dp))

/** Something to play now: a wide card with progress. */
@Composable
private fun WideItem(api: SvalaApi, i: Item, place: String, onLongClick: (() -> Unit)? = null, onClick: () -> Unit) {
    WideCard(
        focusKey = "$place${i.id}",
        image = api.image(i.wideImage, 520),
        title = i.cardTitle(),
        subtitle = i.cardCaption(),
        progress = i.watchedFraction,
        onClick = onClick,
        onLongClick = onLongClick,
    )
}

/** Actions for an item in a Home row: the same ones the web app offers. */
@Composable
private fun ItemMenu(row: HomeRow, item: Item, onDismiss: () -> Unit, run: (suspend (SvalaApi) -> Unit) -> Unit) =
    ActionMenu(
        if (item.kind == ItemKind.Episode) item.seriesTitle ?: item.title else item.title,
        listOf(
            "Remove from ${row.title}" to { run { it.hide(item.id) } },
            "Mark as watched" to { run { it.markPlayed(item.id) } },
        ),
        onDismiss,
    )

@Composable
private fun SeriesPoster(api: SvalaApi, s: Series, place: String) {
    val app = LocalApp.current
    PosterCard(
        focusKey = "${place}s${s.id}",
        image = api.image(s.images.poster, 300),
        title = s.title,
        subtitle = s.caption(),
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
        subtitle = m.posterCaption(),
        progress = m.watchedFraction,
        watched = m.userData.played,
        onClick = { app.push(Screen.Player(m.id)) },
    )
}

@OptIn(androidx.tv.material3.ExperimentalTvMaterial3Api::class)
@Composable
private fun LibraryGrid(api: SvalaApi, catalog: Catalog, lib: Library) {
    LaunchedEffect(lib.id) { catalog.refreshLibrary(lib) }
    val content = catalog.libraryContent[lib.id]
    if (content == null) {
        // Nothing saved for this library yet: say why it's empty instead of a blank page.
        Text(catalog.error?.let { "Can't reach the server: $it" } ?: "Loading ${lib.name}…", color = Dim, modifier = Modifier.padding(48.dp))
        return
    }
    if (content.series.isEmpty() && content.movies.isEmpty()) {
        Text("Nothing in ${lib.name} yet.", color = Dim, modifier = Modifier.padding(48.dp))
        return
    }
    var filter by rememberSaveable(lib.id) { mutableStateOf("") }
    var genre by rememberSaveable(lib.id) { mutableStateOf<String?>(null) }
    var searching by remember { mutableStateOf(false) }
    val genres = remember(content, genre) { content.genres(genre) }
    val shown = content.filtered(filter, genre)
    if (searching) SearchDialog(lib.name, filter, onChange = { filter = it }, onDone = { searching = false })
    // One scroll position per library, kept while visiting a series or playing.
    val state = rememberSaveable(lib.id, saver = LazyGridState.Saver) { LazyGridState() }
    LazyVerticalGrid(
        columns = GridCells.Adaptive(Tokens.posterWidth.dp),
        state = state,
        contentPadding = PaddingValues(start = 48.dp, end = 48.dp, top = 24.dp, bottom = 48.dp),
        horizontalArrangement = Arrangement.spacedBy(20.dp),
        verticalArrangement = Arrangement.spacedBy(28.dp),
    ) {
        // Search and genres, as on the web and the phone.
        item(span = { GridItemSpan(maxLineSpan) }, key = "filters") {
            // Up from the posters returns to the chip used last (Search at first), not whichever
            // chip happens to be straight above.
            val search = remember { FocusRequester() }
            LazyRow(
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                contentPadding = PaddingValues(vertical = 4.dp),
                modifier = Modifier.focusRestorer(search),
            ) {
                item(key = "search") {
                    FilterChip(selected = filter.isNotBlank(), onClick = { searching = true }, modifier = Modifier.focusRequester(search)) {
                        Text(if (filter.isBlank()) "🔍  Search ${lib.name}" else "🔍  “${filter.trim()}”")
                    }
                }
                if (genres.size > 1) {
                    item(key = "all") { FilterChip(selected = genre == null, onClick = { genre = null }) { Text("All") } }
                    items(genres, key = { "g$it" }) { g ->
                        FilterChip(selected = genre == g, onClick = { genre = if (genre == g) null else g }) { Text(g) }
                    }
                }
            }
        }
        if (shown.isEmpty()) {
            item(span = { GridItemSpan(maxLineSpan) }, key = "none") { Text("Nothing matches.", color = Dim) }
        }
        items(shown.series, key = { "s${it.id}" }) { SeriesPoster(api, it, "l${lib.id}") }
        items(shown.movies, key = { "m${it.id}" }) { MoviePoster(api, it, "l${lib.id}") }
    }
}

/** Typing a search with the remote's keyboard (or voice); the grid narrows as you type. */
@Composable
private fun SearchDialog(library: String, text: String, onChange: (String) -> Unit, onDone: () -> Unit) {
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(Unit) {
        runCatching { focus.requestFocus() }
        keyboard?.show()
    }
    androidx.compose.ui.window.Dialog(onDismissRequest = onDone) {
        Column(
            Modifier.background(Panel, RoundedCornerShape(Tokens.radius.dp)).padding(28.dp).width(560.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("Search $library", style = MaterialTheme.typography.titleLarge)
            BasicTextField(
                value = text,
                onValueChange = onChange,
                singleLine = true,
                textStyle = MaterialTheme.typography.titleMedium.copy(color = TextColor),
                cursorBrush = SolidColor(Accent),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { onDone() }),
                modifier = Modifier
                    .fillMaxWidth()
                    .focusRequester(focus)
                    .background(Background, RoundedCornerShape(8.dp))
                    .border(2.dp, Accent, RoundedCornerShape(8.dp))
                    .padding(horizontal = 16.dp, vertical = 12.dp),
            )
            Text("Part of a title is enough. Empty it to show everything.", color = Dim)
        }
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
        Devices()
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
        ActionMenu("${name(d)}", listOf("Sign out" to {
            signingOut = null
            devices = devices?.filter { it.id != d.id }
            app.viewModelScope.launch { runCatching { api.signOutDevice(d.id) }; load() }
        }), onDismiss = { signingOut = null })
    }
    val list = devices ?: return
    Text("Signed in on", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = 16.dp))
    LazyColumn(Modifier.width(640.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        items(list, key = { it.id }) { d ->
            androidx.tv.material3.ListItem(
                selected = false,
                onClick = { if (!d.current) signingOut = d },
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
        Modifier.padding(start = 48.dp, end = 48.dp, top = 12.dp)
            .background(Panel, RoundedCornerShape(Tokens.radius.dp))
            .padding(horizontal = 20.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        Text(
            when (val s = u.state) {
                is Updater.State.Downloading -> "Downloading Svala ${next.versionName}… ${(s.fraction * 100).toInt()} %"
                Updater.State.Installing -> "Installing Svala ${next.versionName}…"
                is Updater.State.Failed -> "Couldn't update: ${s.message}"
                Updater.State.Idle -> if (askedForPermission) "Allow Svala to install apps, then press Back." else "Svala ${next.versionName} is available."
            },
            color = if (u.state is Updater.State.Failed) Bad else TextColor,
        )
        if (u.state is Updater.State.Idle || u.state is Updater.State.Failed) {
            androidx.tv.material3.Button(onClick = {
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
