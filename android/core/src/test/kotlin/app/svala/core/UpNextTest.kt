package app.svala.core

import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class UpNextTest {
    private val next = NextEpisode(5, "The Next One", 1, 2)

    @Test fun countsDownThenPlays() = runTest {
        val u = UpNext(next, "Show", autoplay = true)
        var played = 0
        launch { u.countdown { played++ } }
        advanceTimeBy(UpNext.SECONDS * 1000L - 500)
        assertEquals(0, played)
        assertEquals(1, u.secondsLeft)
        advanceTimeBy(1000)
        assertEquals(1, played)
        assertNull(u.secondsLeft)
    }

    @Test fun cancellingStopsIt() = runTest {
        val u = UpNext(next, "Show", autoplay = true)
        var played = 0
        launch { u.countdown { played++ } }
        advanceTimeBy(3000)
        u.cancel()
        advanceTimeBy(20_000)
        assertEquals(0, played)
    }

    @Test fun withoutAutoplayItOnlyOffers() = runTest {
        val u = UpNext(next, "Show", autoplay = false)
        var played = 0
        u.countdown { played++ }
        assertEquals(0, played)
        assertNull(u.secondsLeft)
    }

    @Test fun labelLeavesOutATitleThatIsJustTheSeries() {
        assertEquals("S1:E2 · The Next One", UpNext(next, "Show", true).label)
        assertEquals("S1:E2", UpNext(next.copy(title = "show"), "Show", true).label)
    }
}
