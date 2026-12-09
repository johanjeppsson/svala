package app.svala.core

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.Request

/**
 * Updates the app from its own server: the server says which version it has (`GET /apps`), and
 * when that's newer than this one the app offers it. Installing goes through Android's package
 * installer, which asks the person to confirm (and, the first time, to allow installs from Svala).
 */
class Updater(private val context: Context, private val platform: String) {
    /** A newer version on the server, or null. */
    var available: ClientApp? by mutableStateOf(null)
        private set

    var state: State by mutableStateOf(State.Idle)
        private set

    sealed interface State {
        data object Idle : State
        /** Downloading; [fraction] is 0–1. */
        data class Downloading(val fraction: Float) : State
        /** Handed to Android, which asks the person to confirm. */
        data object Installing : State
        data class Failed(val message: String) : State
    }

    val installedVersionCode: Long by lazy {
        val info = context.packageManager.getPackageInfo(context.packageName, 0)
        if (Build.VERSION.SDK_INT >= 28) info.longVersionCode else @Suppress("DEPRECATION") info.versionCode.toLong()
    }

    /** Asks the server; quietly leaves things as they are when it can't be reached. */
    suspend fun check(api: SvalaApi) {
        // Back from Android's installer without updating (cancelled, or it failed): offer it again.
        if (state is State.Installing) state = State.Idle
        try {
            available = api.apps().items.firstOrNull { it.platform == platform && it.versionCode > installedVersionCode }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
        }
    }

    /** Whether Android lets Svala install apps; if not, [openInstallSettings] first. */
    fun canInstall(): Boolean = context.packageManager.canRequestPackageInstalls()

    /** Android's page for allowing installs from Svala. */
    fun openInstallSettings() {
        context.startActivity(
            Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${context.packageName}"))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
        )
    }

    /** Downloads [available] and hands it to Android to install. */
    suspend fun install(api: SvalaApi) {
        val app = available ?: return
        if (state is State.Downloading || state is State.Installing) return
        state = State.Downloading(0f)
        state = try {
            withContext(Dispatchers.IO) { download(api, app) }
            State.Installing
        } catch (e: CancellationException) {
            state = State.Idle
            throw e
        } catch (e: Exception) {
            State.Failed(e.message ?: e.javaClass.simpleName)
        }
    }

    private fun download(api: SvalaApi, app: ClientApp) {
        val installer = context.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(context.packageName)
            setSize(app.sizeBytes)
            if (Build.VERSION.SDK_INT >= 31) setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        }
        val id = installer.createSession(params)
        installer.openSession(id).use { session ->
            try {
                val req = Request.Builder().url(api.resolve(app.downloadUrl)).build()
                api.http.newCall(req).execute().use { resp ->
                    if (!resp.isSuccessful) throw java.io.IOException("The server answered ${resp.code} for the update.")
                    val total = resp.body.contentLength().takeIf { it > 0 } ?: app.sizeBytes
                    session.openWrite("svala.apk", 0, total).use { out ->
                        resp.body.byteStream().use { input ->
                            val buf = ByteArray(64 * 1024)
                            var done = 0L
                            var shown = 0f
                            while (true) {
                                val n = input.read(buf)
                                if (n < 0) break
                                out.write(buf, 0, n)
                                done += n
                                val f = (done.toFloat() / total).coerceIn(0f, 1f)
                                if (f - shown >= 0.02f) {
                                    shown = f
                                    state = State.Downloading(f)
                                }
                            }
                        }
                        session.fsync(out)
                    }
                }
                val done = PendingIntent.getBroadcast(
                    context,
                    id,
                    Intent(context, InstallReceiver::class.java),
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
                )
                session.commit(done.intentSender)
            } catch (e: Exception) {
                session.abandon()
                throw e
            }
        }
    }
}

/** Hears back from Android's installer: shows its confirmation when it wants one. */
class InstallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                val confirm = if (Build.VERSION.SDK_INT >= 33) {
                    intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
                } else {
                    @Suppress("DEPRECATION") intent.getParcelableExtra(Intent.EXTRA_INTENT)
                }
                confirm?.let { context.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            }
            // Success replaces this app (it restarts on the new version); failures and
            // cancellations leave the update on offer to try again.
            else -> {}
        }
    }
}
