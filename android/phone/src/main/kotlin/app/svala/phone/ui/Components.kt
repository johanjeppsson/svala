package app.svala.phone.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.core.graphics.toColorInt
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.svala.core.Tokens
import coil3.compose.AsyncImage

/** Artwork with the title shown while there's no image. */
@Composable
fun Art(url: String?, title: String, modifier: Modifier = Modifier) {
    Box(modifier.background(Panel2), contentAlignment = Alignment.Center) {
        Text(title, modifier = Modifier.padding(8.dp), textAlign = TextAlign.Center, color = Dim, fontSize = 13.sp)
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

@Composable
private fun Check(modifier: Modifier) =
    Box(modifier.size(22.dp).clip(CircleShape).background(Accent), contentAlignment = Alignment.Center) {
        Text("✓", color = AccentInk, fontSize = 13.sp, fontWeight = FontWeight.Bold)
    }

/** A card: artwork in [ratio], watched mark and progress, title and caption below. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun Card(
    image: String?,
    title: String,
    caption: String?,
    ratio: Float,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    progress: Float? = null,
    watched: Boolean = false,
    onLongClick: (() -> Unit)? = null,
) {
    Column(modifier.clip(CardShape).combinedClickable(onClick = onClick, onLongClick = onLongClick)) {
        Box(Modifier.fillMaxWidth().aspectRatio(ratio).clip(CardShape)) {
            Art(image, title, Modifier.fillMaxSize())
            if (watched) Check(Modifier.align(Alignment.TopEnd).padding(6.dp))
            if (progress != null && progress > 0f) Progress(progress, Modifier.align(Alignment.BottomCenter))
        }
        Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 14.sp, modifier = Modifier.padding(top = 6.dp))
        if (!caption.isNullOrEmpty()) Text(caption, maxLines = 1, overflow = TextOverflow.Ellipsis, color = Dim, fontSize = 12.sp)
    }
}

/** A 2:3 poster card. */
@Composable
fun PosterCard(
    image: String?, title: String, caption: String?, onClick: () -> Unit,
    width: Dp? = null, progress: Float? = null, watched: Boolean = false, onLongClick: (() -> Unit)? = null,
) = Card(image, title, caption, Tokens.posterRatio, onClick, width?.let { Modifier.width(it) } ?: Modifier, progress, watched, onLongClick)

/** A 16:9 card for episodes and things to continue. */
@Composable
fun WideCard(
    image: String?, title: String, caption: String?, onClick: () -> Unit,
    width: Dp? = null, progress: Float? = null, watched: Boolean = false, onLongClick: (() -> Unit)? = null,
) = Card(image, title, caption, Tokens.wideRatio, onClick, width?.let { Modifier.width(it) } ?: Modifier, progress, watched, onLongClick)

/** A profile's colored square with its initial. */
@Composable
fun Avatar(name: String, color: String, size: Dp) {
    val c = runCatching { Color(color.toColorInt()) }.getOrDefault(Accent)
    Box(Modifier.size(size).clip(AvatarShape).background(c), contentAlignment = Alignment.Center) {
        Text(name.take(1).uppercase(), color = AccentInk, fontWeight = FontWeight.Bold, fontSize = (size.value * 0.42f).sp)
    }
}

/** Actions for something (long-press on a card), as a sheet from the bottom. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ActionSheet(title: String, actions: List<Pair<String, () -> Unit>>, onDismiss: () -> Unit) {
    ModalBottomSheet(onDismissRequest = onDismiss, containerColor = Panel) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 16.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(start = 12.dp, bottom = 8.dp))
            actions.forEach { (label, run) ->
                TextButton(onClick = run, modifier = Modifier.fillMaxWidth()) {
                    Text(label, modifier = Modifier.fillMaxWidth(), color = TextColor, fontSize = 16.sp)
                }
            }
        }
    }
}

/** A centered message, e.g. while loading. */
@Composable
fun Message(text: String, color: Color = Dim) =
    Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) { Text(text, color = color, textAlign = TextAlign.Center) }

/** Height of the system navigation bar (gesture handle), to keep the last row clear of it. */
@Composable
fun navBar(): Dp = androidx.compose.foundation.layout.WindowInsets.navigationBars
    .asPaddingValues().calculateBottomPadding()
