package app.svala.tv

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.svala.core.Home
import app.svala.core.Item
import app.svala.core.Library
import app.svala.core.LibraryKind
import app.svala.core.Series
import app.svala.core.SvalaApi
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope

data class LibraryContent(val series: List<Series>, val movies: List<Item>)

data class SeriesContent(val series: Series, val episodes: List<Item>)

/**
 * What's been loaded from the server, kept while moving between screens so going back shows
 * the same rows at once (and in the same place) while a fresh copy loads.
 */
class Catalog(private val api: SvalaApi) {
    var libraries by mutableStateOf<List<Library>?>(null)
        private set
    var home by mutableStateOf<Home?>(null)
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

    suspend fun refreshSeries(id: Long) = attempt {
        series[id] = SeriesContent(api.seriesById(id), api.episodes(id).items)
    }

    private suspend fun attempt(f: suspend () -> Unit) {
        try {
            f()
            error = null
        } catch (e: Exception) {
            error = e.message ?: e.javaClass.simpleName
        }
    }
}
