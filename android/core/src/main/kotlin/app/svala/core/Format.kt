package app.svala.core

// Text shown the same way in every app (the web app's lib/format.ts has the same rules).

/** "1:02:03" or "2:03". */
fun clock(seconds: Double): String {
    val s = seconds.toLong().coerceAtLeast(0)
    val h = s / 3600
    val m = s % 3600 / 60
    val sec = s % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, sec) else "%d:%02d".format(m, sec)
}

/** "S1:E2" */
fun epCode(season: Long?, episode: Long?): String =
    if (season != null && episode != null) "S$season:E$episode" else ""

/** An episode's own name, or null when it only repeats the series name (no real title known). */
fun Item.episodeName(): String? =
    title.takeUnless { it.isBlank() || it.equals(seriesTitle, ignoreCase = true) }

/** What's playing: "Series · S1:E2 · Name", or "Film · Part 2". */
fun Item.playingTitle(): String =
    if (kind == ItemKind.Episode) {
        listOfNotNull(seriesTitle, epCode(seasonNumber, episodeNumber), episodeName()).joinToString(" · ")
    } else {
        listOfNotNull(title, part?.let { "Part $it" }).joinToString(" · ")
    }

val PlaybackMode.label: String
    get() = when (this) {
        PlaybackMode.DirectPlay -> "Direct play"
        PlaybackMode.Remux -> "Remux"
        PlaybackMode.AudioTranscode -> "Audio converted"
        PlaybackMode.FullTranscode -> "Converted"
    }

/** Absolute URL of a server image at about this many pixels wide. */
fun SvalaApi.image(url: String?, width: Int): String? =
    url?.let { resolve(it + (if ('?' in it) "&" else "?") + "width=$width") }

/** A series' episode to play: the one in progress, else the first unwatched, else the first. */
fun List<Item>.upNext(): Item? =
    firstOrNull { it.userData.positionSeconds > 0 && !it.userData.played }
        ?: firstOrNull { !it.userData.played }
        ?: firstOrNull()

/** How much of an item is watched, 0–1, or null if its length is unknown. */
val Item.watchedFraction: Float?
    get() = durationSeconds?.takeIf { it > 0 }?.let { (userData.positionSeconds / it).toFloat() }

/** Under a series poster: "2019 · 3/10 watched" or "2019 · 10 episodes". */
fun Series.caption(): String = listOfNotNull(
    year?.toString(),
    if (playedEpisodeCount > 0) "$playedEpisodeCount/$episodeCount watched"
    else if (episodeCount == 1L) "1 episode" else "$episodeCount episodes",
).joinToString(" · ")

/** Under a movie poster: "2019 · 1:42:00". */
fun Item.posterCaption(): String = listOfNotNull(year?.toString(), durationSeconds?.let { clock(it) }).joinToString(" · ")

/** A wide card's title: the series for episodes. */
fun Item.cardTitle(): String = if (kind == ItemKind.Episode) seriesTitle ?: title else title

/** A wide card's caption: "S1:E2 · Name · 12:30 left", or the year for films. */
fun Item.cardCaption(): String {
    val left = durationSeconds?.let { it - userData.positionSeconds }
    return listOfNotNull(
        if (kind == ItemKind.Episode) listOfNotNull(epCode(seasonNumber, episodeNumber), episodeName()).joinToString(" · ") else year?.toString(),
        if (userData.positionSeconds > 0 && left != null) "${clock(left)} left" else null,
    ).joinToString(" · ")
}

/** A wide card's image: the episode's still, else the backdrop, else the series'. */
val Item.wideImage: String?
    get() = images.thumb ?: images.backdrop ?: seriesImages?.backdrop ?: seriesImages?.thumb

/** An episode in a list: "2. Name", or "Episode 2" without a real name. */
fun Item.episodeLabel(): String =
    episodeName()?.let { n -> episodeNumber?.let { "$it. $n" } ?: n } ?: "Episode ${episodeNumber ?: ""}"
