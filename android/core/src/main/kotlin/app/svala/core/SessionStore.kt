package app.svala.core

import android.content.Context
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.first

private val Context.store by preferencesDataStore("svala")

/** The server address and signed-in session, kept across app starts. */
class SessionStore(private val context: Context) {
    data class Saved(val server: String?, val token: String?)

    suspend fun load(): Saved = context.store.data.first().let { Saved(it[SERVER], it[TOKEN]) }

    suspend fun saveServer(url: String) {
        context.store.edit {
            if (it[SERVER] != url) it.remove(TOKEN)
            it[SERVER] = url
        }
    }

    suspend fun saveToken(token: String?) {
        context.store.edit { if (token == null) it.remove(TOKEN) else it[TOKEN] = token }
    }

    private companion object {
        val SERVER = stringPreferencesKey("server")
        val TOKEN = stringPreferencesKey("token")
    }
}
