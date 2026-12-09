package app.svala.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.KSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNamingStrategy
import kotlinx.serialization.serializer
import okhttp3.Call
import okhttp3.Callback
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

@OptIn(ExperimentalSerializationApi::class)
val SvalaJson = Json {
    namingStrategy = JsonNamingStrategy.SnakeCase
    ignoreUnknownKeys = true
    explicitNulls = false
    classDiscriminator = "kind"
}

/** The server said no: [problem] explains why. */
class ApiException(val problem: Problem) : IOException(problem.detail) {
    val status get() = problem.status
    val code get() = problem.code
}

/**
 * Client for one Svala server. [token] is the session's bearer token, if signed in.
 */
class SvalaApi(
    val baseUrl: HttpUrl,
    @Volatile var token: String? = null,
    http: OkHttpClient = defaultHttp,
) {
    val http: OkHttpClient = http.newBuilder()
        .addInterceptor { chain ->
            val t = token
            val req = chain.request()
            chain.proceed(
                if (t != null && req.url.host == baseUrl.host && req.url.port == baseUrl.port) {
                    req.newBuilder().header("Authorization", "Bearer $t").build()
                } else {
                    req
                },
            )
        }
        .build()

    /** Absolute URL for a server-relative one (image, stream, subtitle URLs in responses). */
    fun resolve(path: String): String = baseUrl.resolve(path)?.toString() ?: path

    suspend fun info(): ServerInfo = get("system/info")
    suspend fun profiles(): Page<Profile> = get("auth/profiles")
    suspend fun signIn(req: SignInRequest): Session = send("POST", "auth/sessions", req)
    suspend fun signOut() = sendNoContent("DELETE", "auth/sessions/current")
    suspend fun me(): Me = get("me")
    /** The Android apps the server hands out (see [Updater]). */
    suspend fun apps(): ClientAppList = get("apps")

    suspend fun libraries(): Page<Library> = get("libraries", "limit" to "500")
    suspend fun series(libraryId: Long? = null, limit: Int = 500, offset: Int = 0): Page<Series> =
        get("series", "library_id" to libraryId?.toString(), "limit" to "$limit", "offset" to "$offset")
    suspend fun movies(libraryId: Long? = null, limit: Int = 500, offset: Int = 0): Page<Item> =
        get("movies", "library_id" to libraryId?.toString(), "limit" to "$limit", "offset" to "$offset")
    suspend fun seriesById(id: Long): Series = get("series/$id")
    suspend fun episodes(seriesId: Long): Page<Item> = get("series/$seriesId/episodes", "limit" to "500")
    suspend fun item(id: Long): Item = get("items/$id")
    suspend fun home(limit: Int = 24): Home = get("me/home", "limit" to "$limit")
    suspend fun continueWatching(): Page<Item> = get("me/continue-watching", "limit" to "20")
    suspend fun nextUp(): Page<Item> = get("me/next-up", "limit" to "20")

    suspend fun playbackPlan(itemId: Long, req: PlaybackPlanRequest): PlaybackPlan =
        send("POST", "items/$itemId/playback-plan", req)
    suspend fun reportProgress(itemId: Long, positionSeconds: Double) =
        sendNoContent("PUT", "me/items/$itemId/progress", ProgressRequest(positionSeconds))
    suspend fun markPlayed(itemId: Long) = sendNoContent("PUT", "me/items/$itemId/played")
    suspend fun markUnplayed(itemId: Long) = sendNoContent("DELETE", "me/items/$itemId/played")
    suspend fun markSeriesPlayed(seriesId: Long) = sendNoContent("PUT", "me/series/$seriesId/played")
    suspend fun markSeriesUnplayed(seriesId: Long) = sendNoContent("DELETE", "me/series/$seriesId/played")
    suspend fun myDevices(): Page<Device> = get("me/devices", "limit" to "100")
    suspend fun signOutDevice(id: Long) = sendNoContent("DELETE", "me/devices/$id")
    /** Hide from Continue watching and Next up until it's played again. */
    suspend fun hide(itemId: Long) = sendNoContent("PUT", "me/items/$itemId/hidden")

    // ---- plumbing

    private fun url(path: String, query: Array<out Pair<String, String?>>): HttpUrl {
        val b = baseUrl.newBuilder().addPathSegments("api/v1/$path")
        for ((k, v) in query) if (v != null) b.addQueryParameter(k, v)
        return b.build()
    }

    private suspend inline fun <reified T> get(path: String, vararg query: Pair<String, String?>): T =
        decode(serializer(), call(Request.Builder().url(url(path, query)).build()))

    private suspend inline fun <reified B, reified T> send(method: String, path: String, body: B): T =
        decode(serializer(), call(request(method, path, SvalaJson.encodeToString(serializer<B>(), body))))

    private suspend inline fun <reified B> sendNoContent(method: String, path: String, body: B) {
        call(request(method, path, SvalaJson.encodeToString(serializer<B>(), body)))
    }

    private suspend fun sendNoContent(method: String, path: String) {
        call(Request.Builder().url(url(path, emptyArray())).method(method, if (method == "DELETE") null else ByteArray(0).toRequestBody()).build())
    }

    private fun request(method: String, path: String, json: String) =
        Request.Builder().url(url(path, emptyArray())).method(method, json.toRequestBody(JSON)).build()

    private fun <T> decode(s: KSerializer<T>, body: String): T = SvalaJson.decodeFromString(s, body)

    private suspend fun call(req: Request): String = withContext(Dispatchers.IO) {
        val resp = http.newCall(req).await()
        resp.use {
            val body = it.body.string()
            if (!it.isSuccessful) {
                val problem = runCatching { SvalaJson.decodeFromString(Problem.serializer(), body) }.getOrNull()
                    ?: Problem(it.code, "http_${it.code}", it.message, "The server answered ${it.code} ${it.message}.")
                throw ApiException(problem)
            }
            body
        }
    }

    companion object {
        private val JSON = "application/json".toMediaType()

        val defaultHttp: OkHttpClient = OkHttpClient.Builder()
            .connectTimeout(5, TimeUnit.SECONDS)
            .readTimeout(30, TimeUnit.SECONDS)
            .build()

        /**
         * Parses what a person typed as the server address: `192.168.1.5`, `nas:8580`,
         * `http://host:port/`. No scheme means http (LAN); no port means Svala's default 8580.
         */
        fun parseAddress(input: String): HttpUrl? {
            val s = input.trim().trimEnd('/')
            if (s.isEmpty()) return null
            val withScheme = if ("://" in s) s else "http://$s"
            val url = withScheme.toHttpUrlOrNull() ?: return null
            val explicitPort = Regex("^[a-z]+://[^/]+:\\d+").containsMatchIn(withScheme)
            return url.newBuilder().apply { if (!explicitPort) port(DEFAULT_PORT) }.encodedPath("/").build()
        }

        const val DEFAULT_PORT = 8580
    }
}

private suspend fun Call.await(): Response = suspendCancellableCoroutine { cont ->
    enqueue(object : Callback {
        override fun onResponse(call: Call, response: Response) = cont.resume(response)
        override fun onFailure(call: Call, e: IOException) = cont.resumeWithException(e)
    })
    cont.invokeOnCancellation { runCatching { cancel() } }
}
