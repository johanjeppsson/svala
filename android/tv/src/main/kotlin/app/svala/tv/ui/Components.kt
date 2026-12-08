package app.svala.tv.ui

import androidx.compose.foundation.layout.Arrangement
import app.svala.core.Tokens
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.core.graphics.toColorInt
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.tv.material3.Card
import androidx.tv.material3.CardDefaults
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import coil3.compose.AsyncImage

/** Artwork with the title shown while there's no image. */
@Composable
fun Art(url: String?, title: String, modifier: Modifier = Modifier) {
    Box(modifier.background(Panel2), contentAlignment = Alignment.Center) {
        Text(
            title,
            modifier = Modifier.padding(10.dp),
            textAlign = TextAlign.Center,
            style = MaterialTheme.typography.titleSmall,
            color = Dim,
        )
        if (url != null) {
            AsyncImage(
                model = url,
                imageLoader = LocalImages.current,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
            )
        }
    }
}

/** A thin bar showing how much of something is watched. */
@Composable
fun Progress(fraction: Float, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth().height(Tokens.progressHeight.dp).background(Color(0x66000000))) {
        Box(Modifier.fillMaxHeight().fillMaxWidth(fraction.coerceIn(0f, 1f)).background(Accent))
    }
}

/** A 2:3 poster card with a title and subtitle below. */
@Composable
fun PosterCard(
    focusKey: String,
    image: String?,
    title: String,
    subtitle: String?,
    onClick: () -> Unit,
    width: Dp = Tokens.posterWidth.dp,
    progress: Float? = null,
    watched: Boolean = false,
    onLongClick: (() -> Unit)? = null,
) {
    val app = LocalApp.current
    val requester = remember { FocusRequester() }
    RestoreFocus(focusKey, requester)
    Column(Modifier.width(width)) {
        Card(
            onClick = remember(onClick) { { app.focusKey = focusKey; onClick() } },
            onLongClick = onLongClick,
            modifier = Modifier.fillMaxWidth().aspectRatio(Tokens.posterRatio).focusRequester(requester),
            shape = CardDefaults.shape(CardShape),
            scale = CardDefaults.scale(focusedScale = 1.06f),
        ) {
            Box(Modifier.fillMaxSize()) {
                Art(image, title, Modifier.fillMaxSize())
                if (watched) Check(Modifier.align(Alignment.TopEnd).padding(6.dp))
                if (progress != null && progress > 0f) Progress(progress, Modifier.align(Alignment.BottomCenter))
            }
        }
        Caption(title, subtitle)
    }
}

/** A 16:9 card for episodes and things to continue. */
@Composable
fun WideCard(
    focusKey: String,
    image: String?,
    title: String,
    subtitle: String?,
    onClick: () -> Unit,
    width: Dp = Tokens.wideCardWidth.dp,
    progress: Float? = null,
    watched: Boolean = false,
    onLongClick: (() -> Unit)? = null,
) {
    val app = LocalApp.current
    val requester = remember { FocusRequester() }
    RestoreFocus(focusKey, requester)
    Column(Modifier.width(width)) {
        Card(
            onClick = remember(onClick) { { app.focusKey = focusKey; onClick() } },
            onLongClick = onLongClick,
            modifier = Modifier.fillMaxWidth().aspectRatio(Tokens.wideRatio).focusRequester(requester),
            shape = CardDefaults.shape(CardShape),
            scale = CardDefaults.scale(focusedScale = 1.05f),
        ) {
            Box(Modifier.fillMaxSize()) {
                Art(image, title, Modifier.fillMaxSize())
                if (watched) Check(Modifier.align(Alignment.TopEnd).padding(6.dp))
                if (progress != null && progress > 0f) Progress(progress, Modifier.align(Alignment.BottomCenter))
            }
        }
        Caption(title, subtitle)
    }
}

/** Focuses [requester] if this is the card that was opened before coming back here. */
@Composable
fun RestoreFocus(key: String, requester: FocusRequester) {
    val app = LocalApp.current
    LaunchedEffect(Unit) {
        if (app.focusKey == key) {
            app.focusKey = null
            runCatching { requester.requestFocus() }
        }
    }
}

@Composable
private fun Caption(title: String, subtitle: String?) {
    Text(
        title,
        modifier = Modifier.padding(top = 8.dp),
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        style = MaterialTheme.typography.titleSmall,
    )
    if (subtitle != null) {
        Text(subtitle, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = Dim)
    }
}

@Composable
private fun Check(modifier: Modifier) {
    Box(modifier.size(22.dp).clip(RoundedCornerShape(50)).background(Background.copy(alpha = 0.8f)), contentAlignment = Alignment.Center) {
        Text("✓", fontSize = 13.sp, color = Accent, fontWeight = FontWeight.Bold)
    }
}

val AvatarShape = RoundedCornerShape(Tokens.avatarCornerPercent)

/** A profile's colored initial. */
@Composable
fun Avatar(name: String, color: String, size: Dp) {
    val c = runCatching { Color(color.toColorInt()) }.getOrDefault(Accent)
    Box(
        Modifier.size(size).clip(AvatarShape).background(c),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            name.take(1).uppercase(),
            color = AccentInk,
            fontWeight = FontWeight.Bold,
            fontSize = (size.value * 0.42f).sp,
        )
    }
}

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
fun app.svala.core.Item.episodeName(): String? =
    title.takeUnless { it.isBlank() || it.equals(seriesTitle, ignoreCase = true) }

/** A small menu of actions for something (long-press OK on a card). The first is focused. */
@Composable
fun ActionMenu(title: String, actions: List<Pair<String, () -> Unit>>, onDismiss: () -> Unit) {
    val first = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { first.requestFocus() } }
    androidx.compose.ui.window.Dialog(onDismissRequest = onDismiss) {
        Column(
            Modifier
                .background(Panel, androidx.compose.foundation.shape.RoundedCornerShape(Tokens.radius.dp))
                .padding(28.dp)
                .width(420.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(title, style = MaterialTheme.typography.titleLarge)
            actions.forEachIndexed { i, (label, run) ->
                androidx.tv.material3.Button(
                    onClick = run,
                    modifier = Modifier.fillMaxWidth().let { if (i == 0) it.focusRequester(first) else it },
                ) { Text(label) }
            }
            androidx.tv.material3.OutlinedButton(onClick = onDismiss, modifier = Modifier.fillMaxWidth()) { Text("Cancel") }
        }
    }
}
