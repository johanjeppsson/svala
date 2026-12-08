package app.svala.tv

import android.os.Bundle
import app.svala.core.Screen
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.viewModels
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.key
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import app.svala.tv.ui.ConnectScreen
import app.svala.tv.ui.HomeScreen
import app.svala.tv.ui.LocalApp
import app.svala.tv.ui.PlayerScreen
import app.svala.tv.ui.ProfilesScreen
import app.svala.tv.ui.SeriesScreen
import app.svala.tv.ui.SvalaTheme
import app.svala.tv.ui.LocalImages
import app.svala.tv.ui.rememberImageLoader
import androidx.tv.material3.Text

class MainActivity : ComponentActivity() {
    private val vm: TvViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            SvalaTheme {
                val loader = rememberImageLoader(vm.api)
                CompositionLocalProvider(LocalApp provides vm, LocalImages provides loader) {
                    BackHandler(enabled = vm.stack.size > 1) { vm.back() }
                    // Each screen on the back stack keeps its saved state (scroll positions, the
                    // chosen season) so going back returns to the same place.
                    val holder = rememberSaveableStateHolder()
                    val keys = vm.stack.map { it.toString() }
                    val seen = remember { mutableSetOf<String>() }
                    seen += keys.last()
                    LaunchedEffect(keys) {
                        (seen - keys.toSet()).forEach { holder.removeState(it); seen -= it }
                    }
                    // Tells Android when the first useful screen is up ("Fully drawn" in the log),
                    // so start-up time can be measured on a real device.
                    val ready = vm.screen.let { it == Screen.Home && vm.catalog?.home != null || it == Screen.Profiles || it == Screen.Connect }
                    LaunchedEffect(ready) { if (ready) reportFullyDrawn() }
                    holder.SaveableStateProvider(keys.last()) { when (val s = vm.screen) {
                        Screen.Loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { Text("Svala") }
                        Screen.Connect -> ConnectScreen()
                        Screen.Profiles -> ProfilesScreen()
                        Screen.Home -> HomeScreen()
                        is Screen.Series -> SeriesScreen(s.id)
                        is Screen.Player -> key(s.itemId) { PlayerScreen(s.itemId) }
                    } }
                }
            }
        }
    }
}
