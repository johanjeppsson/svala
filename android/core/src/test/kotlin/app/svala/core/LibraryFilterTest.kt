package app.svala.core

import org.junit.Test
import org.junit.Assert.assertEquals

class LibraryFilterTest {
    private fun series(id: Long, title: String, vararg genres: String) =
        Series(id, title, episodeCount = 1, playedEpisodeCount = 0, images = Images(), genres = genres.toList())

    private fun movie(id: Long, title: String, vararg genres: String) =
        Item(id, ItemKind.Movie, title, userData = UserItemData(0.0, false, 0), images = Images(), genres = genres.toList())

    private val content = LibraryContent(
        listOf(series(1, "Moomin", "Animation", "Family"), series(2, "Cops", "Crime"), series(3, "Planet", "Documentary")),
        listOf(
            movie(10, "The Lion", "Animation", "Family"),
            movie(11, "Space Moo", "Animation", "Comedy"),
            movie(12, "Heist", "Crime"),
        ),
    )

    @Test
    fun genresSeenOnlyOnceOrTwiceAreLeftOutUnlessChosen() {
        assertEquals(listOf("Animation"), content.genres())
        assertEquals(listOf("Animation", "Family"), content.genres("Family"))
    }

    @Test
    fun filtersByTitleAndGenreTogether() {
        val byTitle = content.filtered("  moo ", null)
        assertEquals(listOf(1L), byTitle.series.map { it.id })
        assertEquals(listOf(11L), byTitle.movies.map { it.id })
        val both = content.filtered("moo", "Family")
        assertEquals(listOf(1L), both.series.map { it.id })
        assertEquals(emptyList<Long>(), both.movies.map { it.id })
        assertEquals(true, content.filtered("zzz", null).isEmpty())
        assertEquals(content, content.filtered("", null))
    }
}
