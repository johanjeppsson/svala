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
import app.svala.tv.AppViewModel
import coil3.ImageLoader
import coil3.network.okhttp.OkHttpNetworkFetcherFactory
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.RectangleShape

val LocalApp = staticCompositionLocalOf<AppViewModel> { error("no app") }
val LocalImages = staticCompositionLocalOf<ImageLoader> { error("no image loader") }

val Accent = Color(0xFF6AA8FF)
val Background = Color(0xFF0D0F14)
val Dim = Color(0xFF8C96A8)

@Composable
fun SvalaTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Accent,
            onPrimary = Background,
            background = Background,
            surface = Background,
            onSurface = Color(0xFFEEF2F8),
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
            .build()
    }
}

/** Absolute URL of a server image at about this many pixels wide. */
fun SvalaApi.image(url: String?, width: Int): String? =
    url?.let { resolve(it + (if ('?' in it) "&" else "?") + "width=$width") }
