package app.svala.tv

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.viewModels
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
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
    private val vm: AppViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            SvalaTheme {
                val loader = rememberImageLoader(vm.api)
                CompositionLocalProvider(LocalApp provides vm, LocalImages provides loader) {
                    BackHandler(enabled = vm.stack.size > 1) { vm.back() }
                    when (val s = vm.screen) {
                        Screen.Loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { Text("Svala") }
                        Screen.Connect -> ConnectScreen()
                        Screen.Profiles -> ProfilesScreen()
                        Screen.Home -> HomeScreen()
                        is Screen.Series -> SeriesScreen(s.id)
                        is Screen.Player -> PlayerScreen(s.itemId)
                    }
                }
            }
        }
    }
}
