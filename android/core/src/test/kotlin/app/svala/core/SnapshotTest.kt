package app.svala.core

import kotlinx.coroutines.test.runTest
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import java.io.File

/** The next app start shows what this one last loaded, so the copy on disk must read back. */
class SnapshotTest {
    private val server = MockWebServer()
    private val dir = kotlin.io.path.createTempDirectory().toFile()

    @Before fun start() = server.start()
    @After fun stop() {
        server.close()
        dir.deleteRecursively()
    }

    @Test fun homeIsKeptForTheNextStart() = runTest {
        // Libraries and Home are fetched in parallel, so answer by path, not in queue order.
        val libraries = """{"items":[{"id":1,"name":"Films","kind":"movies","item_count":2}],"total":1}"""
        val home = """{"rows":[{"id":"library-1","title":"Films","library_id":1,"style":"poster","can_hide":false,
           "entries":[{"item":{"id":3,"kind":"movie","title":"A Film","provider_ids":{},"file_name":"a.mkv",
           "size_bytes":1,"user_data":{"position_seconds":0,"played":false,"play_count":0},"images":{}}}]}]}"""
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.url.encodedPath
                return when {
                    path.endsWith("/libraries") -> MockResponse.Builder().body(libraries).build()
                    path.endsWith("/me/home") -> MockResponse.Builder().body(home).build()
                    else -> MockResponse.Builder().code(404).build()
                }
            }
        }
        val file = File(dir, "snapshot.json")
        val user = User(7, "Someone", "#6aa8ff", "member")
        val catalog = Catalog(SvalaApi(server.url("/"), "tok"), user, file)
        catalog.refreshHome()
        assertNull(catalog.error)

        val snap = readSnapshot(file)!!
        assertEquals(user, snap.user)
        assertEquals(catalog.libraries, snap.libraries)
        assertEquals(catalog.home, snap.home)
        // And a catalog started from it shows the same at once.
        assertEquals(catalog.home, Catalog(SvalaApi(server.url("/")), user, file, snap).home)
    }

    @Test fun anUnreadableCopyIsIgnored() {
        val file = File(dir, "snapshot.json").apply { writeText("{\"old\":true}") }
        assertNull(readSnapshot(file))
        assertNull(readSnapshot(File(dir, "missing.json")))
    }
}
