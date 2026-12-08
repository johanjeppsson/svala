package app.svala.phone.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.svala.core.Direction
import app.svala.core.LockKind
import app.svala.core.Profile
import app.svala.core.Secret
import kotlinx.coroutines.launch

/** Who's watching? */
@Composable
fun ProfilesScreen() {
    val app = LocalApp.current
    val scope = rememberCoroutineScope()
    var profiles by remember { mutableStateOf<List<Profile>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var unlocking by remember { mutableStateOf<Profile?>(null) }

    LaunchedEffect(app.api) {
        try {
            profiles = app.api?.profiles()?.items
        } catch (e: Exception) {
            error = "Can't load profiles: ${e.message}"
        }
    }

    val u = unlocking
    if (u != null) {
        BackHandler { unlocking = null }
        LockEntry(u, onCancel = { unlocking = null }) { secret -> app.signIn(u.id, secret) }
        return
    }

    Column(
        Modifier.fillMaxSize().safeDrawingPadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(24.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("Who's watching?", style = MaterialTheme.typography.headlineMedium)
        LazyVerticalGrid(
            columns = GridCells.Adaptive(112.dp),
            horizontalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterHorizontally),
            verticalArrangement = Arrangement.spacedBy(20.dp),
            modifier = Modifier.fillMaxWidth(),
        ) {
            items(profiles.orEmpty(), key = { it.id }) { p ->
                Column(
                    Modifier.clip(CardShape).clickable {
                        if (p.lock == LockKind.None) {
                            scope.launch { error = app.signIn(p.id, null) }
                        } else {
                            error = null
                            unlocking = p
                        }
                    }.padding(8.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Avatar(p.name, p.avatarColor, 88.dp)
                    Text(p.name, modifier = Modifier.padding(top = 8.dp), style = MaterialTheme.typography.titleMedium)
                    if (p.lock != LockKind.None) Text(if (p.lock == LockKind.Pin) "PIN" else "Pattern", color = Dim, fontSize = 12.sp)
                }
            }
        }
        error?.let { Text(it, color = Bad) }
        TextButton(onClick = { app.changeServer() }) { Text("Change server (${app.savedServer ?: "?"})", color = Dim) }
    }
}

/** PIN (number pad), pattern (arrow buttons, as on the TV remote) or password. */
@Composable
private fun LockEntry(p: Profile, onCancel: () -> Unit, submit: suspend (Secret) -> String?) {
    val scope = rememberCoroutineScope()
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val pin = remember { mutableStateListOf<Char>() }
    val pattern = remember { mutableStateListOf<Direction>() }
    var usePassword by remember { mutableStateOf(false) }
    var password by remember { mutableStateOf("") }

    fun send(secret: Secret) {
        if (busy) return
        busy = true
        scope.launch {
            error = submit(secret)
            busy = false
            pin.clear()
            pattern.clear()
            password = ""
        }
    }

    Column(
        Modifier.fillMaxSize().safeDrawingPadding().imePadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Avatar(p.name, p.avatarColor, 80.dp)
        Text(p.name, style = MaterialTheme.typography.headlineSmall)
        when {
            usePassword -> {
                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it },
                    singleLine = true,
                    label = { Text("Password") },
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions(onGo = { if (password.isNotEmpty()) send(Secret.Password(password)) }),
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(onClick = { send(Secret.Password(password)) }, enabled = !busy && password.isNotEmpty(), modifier = Modifier.fillMaxWidth()) {
                    Text("Sign in")
                }
            }
            p.lock == LockKind.Pattern -> {
                Text("Enter the pattern.", color = Dim)
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    repeat(maxOf(4, pattern.size)) { i ->
                        Box(Modifier.size(36.dp).clip(CardShape).padding(0.dp), contentAlignment = Alignment.Center) {
                            Text(pattern.getOrNull(i)?.arrow ?: "–", color = Accent, fontSize = 20.sp)
                        }
                    }
                }
                ArrowPad { d -> if (pattern.size < 8) pattern.add(d) }
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    OutlinedButton(onClick = { pattern.clear() }, enabled = pattern.isNotEmpty()) { Text("Clear") }
                    Button(onClick = { send(Secret.Pattern(pattern.toList())) }, enabled = !busy && pattern.size >= 4) { Text("OK") }
                }
            }
            else -> {
                Text("Enter the PIN.", color = Dim)
                Text(if (pin.isEmpty()) "–  –  –  –" else "●".repeat(pin.size).toList().joinToString("  "), fontSize = 28.sp)
                NumberPad(
                    onDigit = {
                        if (pin.size < 8) pin.add(it)
                    },
                    onDelete = { if (pin.isNotEmpty()) pin.removeAt(pin.lastIndex) },
                    onDone = { if (pin.size >= 4) send(Secret.Pin(pin.joinToString(""))) },
                )
            }
        }
        if (!usePassword && p.hasPassword) TextButton(onClick = { usePassword = true }) { Text("Use password instead") }
        error?.let { Text(it, color = Bad, textAlign = TextAlign.Center) }
        if (busy) Text("Signing in…", color = Dim)
        TextButton(onClick = onCancel) { Text("Back", color = Dim) }
    }
}

private val Direction.arrow: String
    get() = when (this) {
        Direction.Up -> "↑"
        Direction.Down -> "↓"
        Direction.Left -> "←"
        Direction.Right -> "→"
    }

@Composable
private fun ArrowPad(onPress: (Direction) -> Unit) {
    @Composable fun key(d: Direction) = FilledTonalButton(onClick = { onPress(d) }, modifier = Modifier.size(72.dp)) { Text(d.arrow, fontSize = 24.sp) }
    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        key(Direction.Up)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            key(Direction.Left)
            Spacer(Modifier.size(72.dp))
            key(Direction.Right)
        }
        key(Direction.Down)
    }
}

@Composable
private fun NumberPad(onDigit: (Char) -> Unit, onDelete: () -> Unit, onDone: () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        listOf("123", "456", "789", "⌫0✓").forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                row.forEach { ch ->
                    val m = Modifier.width(80.dp)
                    when (ch) {
                        '⌫' -> OutlinedButton(onClick = onDelete, modifier = m) { Text("⌫", fontSize = 20.sp) }
                        '✓' -> Button(onClick = onDone, modifier = m) { Text("OK") }
                        else -> FilledTonalButton(onClick = { onDigit(ch) }, modifier = m) { Text("$ch", fontSize = 20.sp) }
                    }
                }
            }
        }
    }
}
