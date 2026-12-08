package app.svala.tv.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Surface
import androidx.tv.material3.darkColorScheme
import app.svala.core.SvalaApi
import app.svala.core.Tokens
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.unit.dp
import app.svala.core.AppViewModel
import coil3.ImageLoader
import coil3.disk.DiskCache
import okio.Path.Companion.toOkioPath
import coil3.network.okhttp.OkHttpNetworkFetcherFactory
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.RectangleShape

val LocalApp = staticCompositionLocalOf<AppViewModel> { error("no app") }
val LocalImages = staticCompositionLocalOf<ImageLoader> { error("no image loader") }

// The shared palette (design/tokens.json), as Compose colors.
val Accent = Color(Tokens.accent)
val AccentInk = Color(Tokens.accentInk)
val Background = Color(Tokens.bg)
val Panel = Color(Tokens.panel)
val Panel2 = Color(Tokens.panel2)
val Line = Color(Tokens.line)
val TextColor = Color(Tokens.text)
val Dim = Color(Tokens.dim)
val Bad = Color(Tokens.bad)

/** Cards, fields: the shared corner radius. */
val CardShape = RoundedCornerShape(Tokens.radius.dp)

@Composable
fun SvalaTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Accent,
            onPrimary = AccentInk,
            background = Background,
            surface = Background,
            onSurface = TextColor,
            surfaceVariant = Panel2,
            onSurfaceVariant = Dim,
            border = Accent,
        ),
    ) {
        Surface(Modifier.fillMaxSize(), shape = RectangleShape) { content() }
    }
}

/** Images come from the server with the session's token. */
@Composable
fun rememberImageLoader(api: SvalaApi?): ImageLoader {
    val context = LocalContext.current
    return remember(api) {
        ImageLoader.Builder(context)
            .components { add(OkHttpNetworkFetcherFactory(callFactory = { api?.http ?: SvalaApi.defaultHttp })) }
            // Artwork is kept on disk (the server marks it immutable), so the next start shows
            // posters at once instead of downloading them again.
            .diskCache {
                DiskCache.Builder()
                    .directory(context.cacheDir.resolve("artwork").toOkioPath())
                    .maxSizeBytes(250L * 1024 * 1024)
                    .build()
            }
            .build()
    }
}
