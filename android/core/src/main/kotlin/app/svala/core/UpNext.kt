package app.svala.core

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.delay

/**
 * The offer at the end of an episode: the next one, counting down to playing it when the
 * profile wants that ([User.autoplayNext]). The apps draw it; this keeps them behaving alike.
 */
class UpNext(val episode: NextEpisode, private val seriesTitle: String?, autoplay: Boolean) {
    /** Seconds until the next episode plays, or null when not counting down (off, or cancelled). */
    var secondsLeft by mutableStateOf(if (autoplay) SECONDS else null)
        private set

    /** Counts down and calls [play] at zero. Returns early once cancelled. */
    suspend fun countdown(play: () -> Unit) {
        while (true) {
            val left = secondsLeft ?: return
            if (left <= 0) {
                secondsLeft = null
                play()
                return
            }
            delay(1000)
            secondsLeft = secondsLeft?.minus(1)
        }
    }

    fun cancel() {
        secondsLeft = null
    }

    /** "S1:E2 · Title" */
    val label: String
        get() = listOf(
            epCode(episode.seasonNumber, episode.episodeNumber),
            // No real title is known when it only repeats the series name.
            episode.title.trim().takeUnless { it.equals(seriesTitle, ignoreCase = true) } ?: "",
        )
            .filter { it.isNotEmpty() }
            .joinToString(" · ")

    companion object {
        const val SECONDS = 10
    }
}
