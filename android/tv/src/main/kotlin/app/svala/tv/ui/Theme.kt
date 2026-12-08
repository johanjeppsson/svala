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
import app.svala.tv.AppViewModel
import coil3.ImageLoader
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
            .build()
    }
}

/** Absolute URL of a server image at about this many pixels wide. */
fun SvalaApi.image(url: String?, width: Int): String? =
    url?.let { resolve(it + (if ('?' in it) "&" else "?") + "width=$width") }
