package app.svala.core

import kotlinx.coroutines.test.runTest
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test

class ApiTest {
    private val server = MockWebServer()

    @Before fun start() = server.start()
    @After fun stop() = server.close()

    private fun api(token: String? = null) = SvalaApi(server.url("/"), token)

    @Test fun addresses() {
        assertEquals("http://192.168.1.5:8580/", SvalaApi.parseAddress("192.168.1.5")?.toString())
        assertEquals("http://nas:9000/", SvalaApi.parseAddress(" nas:9000/ ")?.toString())
        assertEquals("https://svala.example:8580/", SvalaApi.parseAddress("https://svala.example")?.toString())
        assertNull(SvalaApi.parseAddress(""))
    }

    @Test fun decodesSnakeCaseAndSendsToken() = runTest {
        server.enqueue(MockResponse.Builder().body(
            """{"items":[{"id":3,"kind":"movie","title":"A Film","provider_ids":{},"file_name":"a.mkv",
               "size_bytes":1,"user_data":{"position_seconds":12.5,"played":false,"play_count":0},
               "images":{"poster":"/api/v1/images/1?v=a"},"new_field":true}],"total":1}""",
        ).build())
        val page = api("tok").movies(libraryId = 2)
        assertEquals(12.5, page.items[0].userData.positionSeconds, 0.0)
        assertEquals("/api/v1/images/1?v=a", page.items[0].images.poster)
        val req = server.takeRequest()
        assertEquals("Bearer tok", req.headers["Authorization"])
        assertEquals("/api/v1/movies?library_id=2&limit=500&offset=0", req.target)
    }

    @Test fun secretsCarryTheirKind() = runTest {
        server.enqueue(MockResponse.Builder().body(
            """{"token":"t","expires_at":"x","user":{"id":1,"name":"A","avatar_color":"blue","role":"user"}}""",
        ).build())
        api().signIn(SignInRequest(1, Secret.Pattern(listOf(Direction.Up, Direction.Left)), "TV"))
        val body = server.takeRequest().body!!.utf8()
        assertEquals("""{"user_id":1,"secret":{"kind":"pattern","value":["up","left"]},"device_name":"TV"}""", body)
    }

    @Test fun problemsBecomeExceptions() = runTest {
        server.enqueue(MockResponse.Builder().code(401).body(
            """{"type":"about:blank","title":"Unauthorized","status":401,"detail":"Wrong PIN.","code":"invalid_credentials"}""",
        ).build())
        try {
            api().me()
            fail()
        } catch (e: ApiException) {
            assertEquals("invalid_credentials", e.code)
            assertTrue(e.message!!.contains("Wrong PIN"))
        }
    }

    @Test fun homeEntriesAreSeriesOrItems() = runTest {
        server.enqueue(MockResponse.Builder().body(
            """{"rows":[{"id":"library-2","kind":"library","title":"Kids","library_id":2,"style":"poster","entries":[
               {"series":{"id":5,"title":"A Show","episode_count":3,"played_episode_count":0,"images":{}}},
               {"item":{"id":9,"kind":"movie","title":"A Film","user_data":{"position_seconds":0,"played":false,"play_count":0},"images":{}}}]}]}""",
        ).build())
        val row = api("t").home().rows.single()
        assertEquals(HomeRowStyle.Poster, row.style)
        assertEquals(2L, row.libraryId)
        assertEquals(5L, row.entries[0].series?.id)
        assertEquals(9L, row.entries[1].item?.id)
        assertEquals("/api/v1/me/home?limit=24", server.takeRequest().target)
    }
}
