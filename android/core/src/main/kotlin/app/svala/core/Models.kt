// Types of the Svala HTTP API (see docs/openapi.json). JSON field names are snake_case; the
// `Json` in Api.kt maps them. Unknown fields are ignored so older apps keep working.
package app.svala.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class Page<T>(val items: List<T>, val total: Long)

@Serializable
data class ServerInfo(val name: String, val version: String, val apiVersion: String, val setupRequired: Boolean)

@Serializable
enum class LockKind {
    @SerialName("none") None,
    @SerialName("pin") Pin,
    @SerialName("pattern") Pattern,
}

@Serializable
enum class Direction {
    @SerialName("up") Up,
    @SerialName("down") Down,
    @SerialName("left") Left,
    @SerialName("right") Right,
}

@Serializable
data class Profile(
    val id: Long,
    val name: String,
    val avatarColor: String,
    val lock: LockKind,
    val hasPassword: Boolean,
)

/** Proof of the right to use a profile. */
@Serializable
sealed interface Secret {
    @Serializable @SerialName("pin")
    data class Pin(val value: String) : Secret

    @Serializable @SerialName("pattern")
    data class Pattern(val value: List<Direction>) : Secret

    /** The profile's (admin) password, as an alternative to its PIN or pattern. */
    @Serializable @SerialName("password")
    data class Password(val value: String) : Secret
}

@Serializable
data class SignInRequest(val userId: Long, val secret: Secret? = null, val deviceName: String? = null)

@Serializable
data class User(
    val id: Long,
    val name: String,
    val avatarColor: String,
    val role: String,
    /** When an episode ends, play the next one after a countdown. */
    val autoplayNext: Boolean = true,
)

@Serializable
data class Session(val token: String, val user: User, val expiresAt: String)

@Serializable
data class Me(val user: User)

@Serializable
enum class LibraryKind {
    @SerialName("tv") Tv,
    @SerialName("movies") Movies,
    @SerialName("mixed") Mixed,
}

@Serializable
data class Library(val id: Long, val name: String, val kind: LibraryKind, val itemCount: Long)

/** Artwork URLs (server-relative). Append `&width=` for a smaller copy. */
@Serializable
data class Images(
    val poster: String? = null,
    val backdrop: String? = null,
    val logo: String? = null,
    val banner: String? = null,
    val thumb: String? = null,
)

@Serializable
data class Series(
    val id: Long,
    val title: String,
    val year: Long? = null,
    val overview: String? = null,
    val episodeCount: Long,
    val playedEpisodeCount: Long,
    val images: Images,
    /** From TMDB once identified, e.g. ["Comedy", "Family"]. */
    val genres: List<String> = emptyList(),
    /** TMDB user rating, 0–10. */
    val rating: Double? = null,
    /** Age rating ready to show, e.g. "7+", "Btl", "PG-13". */
    val ageRating: String? = null,
)

@Serializable
enum class ItemKind {
    @SerialName("movie") Movie,
    @SerialName("episode") Episode,
}

@Serializable
data class VideoInfo(val codec: String, val width: Int, val height: Int, val bitDepth: Int)

@Serializable
data class UserItemData(val positionSeconds: Double, val played: Boolean, val playCount: Long)

@Serializable
data class Item(
    val id: Long,
    val kind: ItemKind,
    val title: String,
    val year: Long? = null,
    val overview: String? = null,
    val durationSeconds: Double? = null,
    val seriesId: Long? = null,
    val seriesTitle: String? = null,
    val seasonNumber: Long? = null,
    val episodeNumber: Long? = null,
    val video: VideoInfo? = null,
    val probeError: String? = null,
    val userData: UserItemData,
    val images: Images,
    val seriesImages: Images? = null,
    /** For a film split over several files: which part this is, from 1. */
    val part: Long? = null,
    /** The part to play when this one ends. */
    val nextPartId: Long? = null,
    /** From TMDB once identified (movies; empty for episodes). */
    val genres: List<String> = emptyList(),
    /** TMDB user rating, 0–10. */
    val rating: Double? = null,
    /** Age rating ready to show, e.g. "7+", "Btl", "PG-13". */
    val ageRating: String? = null,
    /** Every version of the title when there are several (only from [SvalaApi.item]). */
    val versions: List<ItemVersion> = emptyList(),
    /** For episodes: the one to offer when this ends (only from [SvalaApi.item]). */
    val nextEpisode: NextEpisode? = null,
)

/** The episode after another, for the "Up next" card. */
@Serializable
data class NextEpisode(
    val id: Long,
    val title: String,
    val seasonNumber: Long? = null,
    val episodeNumber: Long? = null,
    val images: Images = Images(),
)

/** One version of a title (another cut, quality or copy). */
@Serializable
data class ItemVersion(val id: Long, val label: String, val fileName: String)

/** What this device can play; the server decides how to deliver media from it. */
@Serializable
data class ClientCapabilities(
    val name: String,
    val containers: List<String>,
    val videoCodecs: List<String>,
    val audioCodecs: List<String>,
    val audioTrackSwitching: Boolean,
)

@Serializable
data class PlaybackPlanRequest(val capabilities: ClientCapabilities, val audioStreamIndex: Int? = null)

@Serializable
enum class PlaybackMode {
    @SerialName("direct_play") DirectPlay,
    @SerialName("remux") Remux,
    @SerialName("audio_transcode") AudioTranscode,
    @SerialName("full_transcode") FullTranscode,
}

@Serializable
enum class SeekMethod {
    /** Seek within `url` as usual. */
    @SerialName("native") Native,
    /** Load `url` again with `start_seconds` set: the stream is produced on the fly. */
    @SerialName("restart") Restart,
}

@Serializable
data class AudioStream(
    val index: Int,
    val codec: String,
    val channels: Int,
    val language: String? = null,
    val label: String,
    val default: Boolean,
    val selected: Boolean,
)

@Serializable
data class SubtitleTrack(
    val id: String,
    val codec: String,
    val language: String? = null,
    val label: String,
    val forced: Boolean,
    val default: Boolean,
    val url: String? = null,
    val unavailableReason: String? = null,
    /** `embedded` (in the video file) or `external` (a file next to it). */
    val source: String? = null,
)

@Serializable
data class PlaybackPlan(
    val itemId: Long,
    val mode: PlaybackMode,
    val summary: String,
    val reasons: List<String>,
    val url: String,
    val seekMethod: SeekMethod,
    val durationSeconds: Double? = null,
    val audioStreams: List<AudioStream>,
    val subtitles: List<SubtitleTrack>,
    /** False: embedded subtitles haven't been extracted yet, so the first one takes a while. */
    val subtitlesReady: Boolean = true,
)

/** The home screen's rows, in order, as the server decides them. */
@Serializable
data class Home(val rows: List<HomeRow>)

@Serializable
enum class HomeRowStyle {
    /** 16:9 images with progress: things to play directly. */
    @SerialName("wide") Wide,
    /** 2:3 posters: things to browse. */
    @SerialName("poster") Poster,
}

@Serializable
data class HomeRow(
    /** Stable key, e.g. `continue_watching` or `library-3`. */
    val id: String,
    val title: String,
    val libraryId: Long? = null,
    val style: HomeRowStyle,
    /** Entries can be hidden from this row ([SvalaApi.hide]). */
    val canHide: Boolean = false,
    val entries: List<HomeEntry>,
)

/** A movie or episode to play, or a series to open: exactly one is set. */
@Serializable
data class HomeEntry(val item: Item? = null, val series: Series? = null)

@Serializable
data class ProgressRequest(val positionSeconds: Double)

/** An API error (RFC 9457 problem details). */
@Serializable
data class Problem(val status: Int, val code: String, val title: String, val detail: String)

/** A signed-in device (session) of the current user. */
@Serializable
data class Device(
    val id: Long,
    val deviceName: String? = null,
    val client: String? = null,
    val lastSeenAt: String,
    val current: Boolean,
    val nowPlaying: String? = null,
)

/** "7+ · Comedy · Family · ★ 7.4": age rating, the first genres and the rating, as the web app shows them. */
fun genresAndRating(genres: List<String>, rating: Double?, ageRating: String? = null, max: Int = 3): String =
    (listOfNotNull(ageRating) + genres.take(max) + listOfNotNull(rating?.let { "★ %.1f".format(java.util.Locale.ROOT, it) }))
        .joinToString(" · ")

/** An app the server hands out, so the apps can update without an app store. */
@Serializable
data class ClientApp(
    /** `phone` or `tv`. */
    val platform: String,
    val versionCode: Long,
    val versionName: String,
    val sizeBytes: Long,
    val downloadUrl: String,
)

@Serializable
data class ClientAppList(val items: List<ClientApp>)
