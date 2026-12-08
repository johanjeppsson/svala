package app.svala.core

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import java.io.File

data class LibraryContent(val series: List<Series>, val movies: List<Item>) {
    /**
     * Genres to offer as filters, most common first. Genres with only a title or two are noise,
     * so they're left out, except [selected], which always shows.
     */
    fun genres(selected: String? = null): List<String> =
        (series.flatMap { it.genres } + movies.flatMap { it.genres })
            .groupingBy { it }.eachCount()
            .filter { (g, n) -> n >= 3 || g == selected }
            .entries.sortedWith(compareByDescending<Map.Entry<String, Int>> { it.value }.thenBy { it.key })
            .map { it.key }

    /** What's left with [query] in the title and, if given, in [genre] (as on the web). */
    fun filtered(query: String, genre: String?): LibraryContent {
        val q = query.trim()
        fun matches(title: String, gs: List<String>) =
            (q.isEmpty() || title.contains(q, ignoreCase = true)) && (genre == null || genre in gs)
        return LibraryContent(series.filter { matches(it.title, it.genres) }, movies.filter { matches(it.title, it.genres) })
    }

    fun isEmpty() = series.isEmpty() && movies.isEmpty()
}

data class SeriesContent(val series: Series, val episodes: List<Item>)

/** What the app showed last time, so the next start can show it at once. */
@Serializable
data class Snapshot(val user: User, val libraries: List<Library>, val home: Home)

/**
 * What's been loaded from the server, kept while moving between screens so going back shows
 * the same rows at once (and in the same place) while a fresh copy loads. Home is also kept on
 * disk ([snapshotFile]) for the next app start.
 */
class Catalog(
    private val api: SvalaApi,
    private val user: User?,
    private val snapshotFile: File?,
    start: Snapshot? = null,
) {
    var libraries by mutableStateOf(start?.libraries)
        private set
    var home by mutableStateOf(start?.home)
        private set

    /** Takes an item out of a Home row at once, before the server is asked to. */
    fun dropFromHome(rowId: String, itemId: Long) {
        val h = home ?: return
        home = h.copy(rows = h.rows.map { r ->
            if (r.id == rowId) r.copy(entries = r.entries.filter { it.item?.id != itemId }) else r
        }.filter { it.entries.isNotEmpty() })
    }
    var error by mutableStateOf<String?>(null)
        private set
    val libraryContent = mutableStateMapOf<Long, LibraryContent>()
    val series = mutableStateMapOf<Long, SeriesContent>()

    suspend fun refreshHome() = attempt {
        coroutineScope {
            val libs = async { api.libraries().items }
            val h = async { api.home() }
            libraries = libs.await()
            home = h.await()
        }
        val u = user ?: return@attempt
        val snap = Snapshot(u, libraries ?: return@attempt, home ?: return@attempt)
        snapshotFile?.let { f -> withContext(Dispatchers.IO) { writeSnapshot(f, snap) } }
    }

    suspend fun refreshLibrary(lib: Library) = attempt {
        libraryContent[lib.id] = coroutineScope {
            val s = async { if (lib.kind == LibraryKind.Movies) emptyList() else api.series(lib.id).items }
            val m = async { if (lib.kind == LibraryKind.Tv) emptyList() else api.movies(lib.id).items }
            LibraryContent(s.await(), m.await())
        }
    }

    /** Shows episodes as watched or not at once, before the server is asked to. */
    fun markEpisodes(seriesId: Long, ids: Set<Long>, played: Boolean) {
        val c = series[seriesId] ?: return
        val episodes = c.episodes.map { e ->
            if (e.id in ids) e.copy(userData = e.userData.copy(played = played, positionSeconds = 0.0)) else e
        }
        series[seriesId] = SeriesContent(
            c.series.copy(playedEpisodeCount = episodes.count { it.userData.played }.toLong()),
            episodes,
        )
    }

    /** Why a series couldn't be loaded, per series, so another screen's failure never shows there. */
    val seriesError = mutableStateMapOf<Long, String>()

    suspend fun refreshSeries(id: Long) {
        try {
            series[id] = SeriesContent(api.seriesById(id), api.episodes(id).items)
            seriesError.remove(id)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            seriesError[id] = e.message ?: e.javaClass.simpleName
        }
    }

    private suspend fun attempt(f: suspend () -> Unit) {
        try {
            f()
            error = null
        } catch (e: CancellationException) {
            // Leaving a screen cancels its loading; that is not an error to show.
            throw e
        } catch (e: Exception) {
            error = e.message ?: e.javaClass.simpleName
        }
    }
}

/** The snapshot in [f], or null if there is none or it can't be read (e.g. an older format). */
fun readSnapshot(f: File): Snapshot? =
    runCatching { SvalaJson.decodeFromString(Snapshot.serializer(), f.readText()) }.getOrNull()

private fun writeSnapshot(f: File, s: Snapshot) {
    runCatching {
        val tmp = File(f.path + ".tmp")
        tmp.writeText(SvalaJson.encodeToString(Snapshot.serializer(), s))
        tmp.renameTo(f)
    }
}
