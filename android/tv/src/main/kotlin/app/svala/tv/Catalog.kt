package app.svala.tv

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.svala.core.Item
import app.svala.core.Library
import app.svala.core.LibraryKind
import app.svala.core.Series
import app.svala.core.SvalaApi
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope

data class Shelf(val library: Library, val series: List<Series>, val movies: List<Item>)

data class HomeData(val cont: List<Item>, val next: List<Item>, val shelves: List<Shelf>)

data class LibraryContent(val series: List<Series>, val movies: List<Item>)

data class SeriesContent(val series: Series, val episodes: List<Item>)

/**
 * What's been loaded from the server, kept while moving between screens so going back shows
 * the same rows at once (and in the same place) while a fresh copy loads.
 */
class Catalog(private val api: SvalaApi) {
    var libraries by mutableStateOf<List<Library>?>(null)
        private set
    var home by mutableStateOf<HomeData?>(null)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    val libraryContent = mutableStateMapOf<Long, LibraryContent>()
    val series = mutableStateMapOf<Long, SeriesContent>()

    suspend fun refreshHome() = attempt {
        val libs = api.libraries().items
        libraries = libs
        home = coroutineScope {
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
    }

    suspend fun refreshLibrary(lib: Library) = attempt {
        libraryContent[lib.id] = coroutineScope {
            val s = async { if (lib.kind == LibraryKind.Movies) emptyList() else api.series(lib.id).items }
            val m = async { if (lib.kind == LibraryKind.Tv) emptyList() else api.movies(lib.id).items }
            LibraryContent(s.await(), m.await())
        }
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
