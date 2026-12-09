package app.svala.core

import android.app.Application
import android.os.Build
import android.provider.Settings
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import java.io.File
import okhttp3.HttpUrl.Companion.toHttpUrl

/** Where the user is. The last entry of the back stack is on screen. */
sealed interface Screen {
    data object Loading : Screen
    data object Connect : Screen
    data object Profiles : Screen
    data object Home : Screen
    data class Series(val id: Long) : Screen
    data class Player(val itemId: Long) : Screen
}

/**
 * App state shared by the TV and phone apps: the server, the signed-in profile, loaded content
 * and where the user is. Each app subclasses it with its name (see [capabilities]) and which
 * build it is (`phone` or `tv`, for [updater]).
 */
abstract class AppViewModel(app: Application, clientName: String, platform: String) : AndroidViewModel(app) {
    /** Newer versions of this app from the server (see [Updater]). */
    val updater = Updater(app, platform)

    private val store = SessionStore(app)
    private val snapshotFile = File(app.filesDir, "snapshot.json")

    /** The server, once connected. */
    var api: SvalaApi? by mutableStateOf(null)
        private set

    /** Loaded content for the signed-in profile. */
    var catalog: Catalog? by mutableStateOf(null)
        private set

    /**
     * The card each screen in the stack last opened something from, so coming back focuses it.
     * Kept per screen: a library → series → player → back → back keeps both places.
     */
    private val focusKeys = mutableMapOf<Int, String>()
    var focusKey: String?
        get() = focusKeys[stack.lastIndex]
        set(v) {
            if (v == null) focusKeys.remove(stack.lastIndex) else focusKeys[stack.lastIndex] = v
        }
    var user: User? by mutableStateOf(null)
        private set
    val stack = mutableStateListOf<Screen>(Screen.Loading)

    /** Selected tab on Home, kept while visiting a series or the player. */
    var homeTab by mutableIntStateOf(0)
    val screen: Screen get() = stack.last()

    val capabilities by lazy { DeviceCapabilities.detect(clientName) }

    /** This device's name in the server's device lists. */
    val deviceName: String =
        Settings.Global.getString(app.contentResolver, Settings.Global.DEVICE_NAME)
            ?: listOfNotNull(Build.MANUFACTURER.replaceFirstChar { it.uppercase() }, Build.MODEL).joinToString(" ")

    init {
        viewModelScope.launch {
            val saved = store.load()
            val server = saved.server
            if (server == null) {
                reset(Screen.Connect)
                return@launch
            }
            val a = SvalaApi(server.toHttpUrl(), saved.token)
            api = a
            if (saved.token == null) {
                reset(Screen.Profiles)
                return@launch
            }
            // Signed in: show Home straight away, from last time's copy if there is one, and
            // check the session while Home loads a fresh copy (one round trip, not two in a row).
            val snap = withIo { readSnapshot(snapshotFile) }
            user = snap?.user
            catalog = Catalog(a, snap?.user, snapshotFile, snap)
            reset(Screen.Home)
            val me = async { runCatching { a.me().user } }
            me.await().onSuccess { u ->
                if (u.id != snap?.user?.id) {
                    // Not the profile the copy was for: start that profile's catalog afresh.
                    user = u
                    catalog = Catalog(a, u, snapshotFile)
                }
            }.onFailure { e ->
                if (e is ApiException) {
                    // Signed out elsewhere (or expired): pick a profile again.
                    store.saveToken(null)
                    a.token = null
                    forget()
                    reset(Screen.Profiles)
                } else if (snap == null) {
                    // Server unreachable and nothing to show: let the person retry or change
                    // the address.
                    reset(Screen.Connect)
                }
                // Unreachable with a copy: keep showing it (Home says it can't reach the server).
            }
        }
    }

    private suspend fun <T> withIo(f: () -> T): T =
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { f() }

    /** Forgets the last profile's content, on disk too. */
    private fun forget() {
        user = null
        catalog = null
        snapshotFile.delete()
    }

    fun push(s: Screen) {
        focusKeys.remove(stack.size) // a fresh screen: nothing to come back to yet
        stack.add(s)
    }

    /** Swaps the current screen, e.g. the player moving on to the next part of a film. */
    fun replace(s: Screen) {
        stack[stack.lastIndex] = s
    }

    /** Back: false when there's nowhere to go back to (the app should close). */
    fun back(): Boolean {
        if (stack.size <= 1) return false
        stack.removeAt(stack.lastIndex)
        return true
    }

    private fun reset(s: Screen) {
        focusKeys.clear()
        stack.clear()
        stack.add(s)
    }

    val savedServer: String? get() = api?.baseUrl?.let { "${it.host}${if (it.port != SvalaApi.DEFAULT_PORT) ":${it.port}" else ""}" }

    /** Checks the address answers as a Svala server and remembers it. */
    suspend fun connect(address: String): String? {
        val url = SvalaApi.parseAddress(address) ?: return "That doesn't look like an address."
        val a = SvalaApi(url)
        return try {
            val info = a.info()
            if (info.name != "Svala") return "Something answered at $url, but it isn't Svala."
            if (info.setupRequired) return "This server isn't set up yet. Finish setup in a web browser at $url"
            store.saveServer(url.toString())
            api = a
            reset(Screen.Profiles)
            null
        } catch (e: Exception) {
            "Can't reach $url (${e.message ?: e.javaClass.simpleName}). Is the server running?"
        }
    }

    fun changeServer() = reset(Screen.Connect)

    suspend fun signIn(userId: Long, secret: Secret?): String? {
        val a = api ?: return "Not connected."
        return try {
            val s = a.signIn(SignInRequest(userId, secret, deviceName))
            a.token = s.token
            store.saveToken(s.token)
            if (s.user.id != user?.id) snapshotFile.delete()
            user = s.user
            catalog = Catalog(a, s.user, snapshotFile)
            homeTab = 0
            reset(Screen.Home)
            null
        } catch (e: ApiException) {
            e.problem.detail
        } catch (e: Exception) {
            "Can't reach the server: ${e.message}"
        }
    }

    fun switchProfile() {
        val a = api ?: return
        viewModelScope.launch {
            runCatching { a.signOut() }
            a.token = null
            store.saveToken(null)
            forget()
            reset(Screen.Profiles)
        }
    }
}
