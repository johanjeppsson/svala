package app.svala.tv.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.foundation.focusable
import androidx.compose.ui.input.key.nativeKeyCode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.BorderStroke
import androidx.tv.material3.Border
import androidx.tv.material3.Button
import androidx.tv.material3.Card
import androidx.tv.material3.CardDefaults
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.OutlinedButton
import androidx.tv.material3.Text
import app.svala.core.Direction
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.border
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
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
    val first = remember { FocusRequester() }

    LaunchedEffect(app.api) {
        try {
            profiles = app.api?.profiles()?.items
        } catch (e: Exception) {
            error = "Can't load profiles: ${e.message}"
        }
    }
    LaunchedEffect(profiles, unlocking) {
        if (profiles?.isNotEmpty() == true && unlocking == null) runCatching { first.requestFocus() }
    }

    fun choose(p: Profile) {
        if (p.lock == LockKind.None) {
            scope.launch { error = app.signIn(p.id, null) }
        } else {
            error = null
            unlocking = p
        }
    }

    val u = unlocking
    if (u != null) {
        LockEntry(u, onCancel = { unlocking = null }) { secret ->
            app.signIn(u.id, secret)
        }
        return
    }

    Column(
        Modifier.fillMaxSize().padding(64.dp),
        verticalArrangement = Arrangement.spacedBy(36.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("Who's watching?", style = MaterialTheme.typography.displaySmall)
        LazyRow(horizontalArrangement = Arrangement.spacedBy(32.dp)) {
            items(profiles.orEmpty(), key = { it.id }) { p ->
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Card(
                        onClick = { choose(p) },
                        modifier = Modifier.size(140.dp).let { if (p == profiles?.first()) it.focusRequester(first) else it },
                        shape = CardDefaults.shape(AvatarShape),
                        colors = CardDefaults.colors(containerColor = Color.Transparent, focusedContainerColor = Color.Transparent),
                        border = CardDefaults.border(
                            focusedBorder = Border(BorderStroke(3.dp, Color.White), inset = 4.dp, shape = AvatarShape),
                        ),
                        scale = CardDefaults.scale(focusedScale = 1.1f),
                    ) { Avatar(p.name, p.avatarColor, 140.dp) }
                    Text(p.name, modifier = Modifier.padding(top = 12.dp), style = MaterialTheme.typography.titleMedium)
                    if (p.lock != LockKind.None) Text(if (p.lock == LockKind.Pin) "PIN" else "Pattern", color = Dim, fontSize = 12.sp)
                }
            }
        }
        error?.let { Text(it, color = Bad) }
        OutlinedButton(onClick = { app.changeServer() }) { Text("Change server (${app.savedServer ?: "?"})") }
    }
}

/** PIN (number pad or the remote's digits) or pattern (D-pad presses, OK to finish). */
@Composable
private fun LockEntry(p: Profile, onCancel: () -> Unit, submit: suspend (Secret) -> String?) {
    val scope = rememberCoroutineScope()
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val pin = remember { mutableStateListOf<Char>() }
    val pattern = remember { mutableStateListOf<Direction>() }
    val focus = remember { FocusRequester() }
    var usePassword by remember { mutableStateOf(false) }
    var password by remember { mutableStateOf("") }
    LaunchedEffect(usePassword) { runCatching { focus.requestFocus() } }

    fun send(secret: Secret = if (p.lock == LockKind.Pin) Secret.Pin(pin.joinToString("")) else Secret.Pattern(pattern.toList())) {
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
        Modifier.fillMaxSize().padding(64.dp),
        verticalArrangement = Arrangement.spacedBy(24.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Avatar(p.name, p.avatarColor, 96.dp)
        Text(p.name, style = MaterialTheme.typography.headlineSmall)
        if (usePassword) {
            BackHandler { usePassword = false }
            Text("Enter the password.", color = Dim)
            PasswordField(password, { password = it }, focus) { if (password.isNotEmpty()) send(Secret.Password(password)) }
            Button(onClick = { send(Secret.Password(password)) }, enabled = !busy && password.isNotEmpty()) { Text("Sign in") }
        } else if (p.lock == LockKind.Pattern) {
            Text(
                "Enter the pattern with the arrow keys, then press OK. Back clears." +
                    if (p.hasPassword && pattern.isEmpty()) "\nPress OK now to use the password instead." else "",
                color = Dim,
                textAlign = TextAlign.Center,
            )
            Row(
                Modifier
                    .focusRequester(focus)
                    .onPreviewKeyEvent { e ->
                        if (e.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                        when (e.key) {
                            Key.DirectionUp -> pattern.add(Direction.Up)
                            Key.DirectionDown -> pattern.add(Direction.Down)
                            Key.DirectionLeft -> pattern.add(Direction.Left)
                            Key.DirectionRight -> pattern.add(Direction.Right)
                            Key.DirectionCenter, Key.Enter -> when {
                                pattern.size >= 4 -> send()
                                pattern.isEmpty() && p.hasPassword -> usePassword = true
                            }
                            Key.Back -> if (pattern.isEmpty()) onCancel() else pattern.clear()
                            else -> return@onPreviewKeyEvent false
                        }
                        if (pattern.size > 8) pattern.removeAt(0)
                        true
                    }
                    .focusable(),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                repeat(maxOf(4, pattern.size)) { i ->
                    Box(
                        Modifier.size(44.dp).background(Panel2, CardShape),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            when (pattern.getOrNull(i)) {
                                Direction.Up -> "↑"; Direction.Down -> "↓"; Direction.Left -> "←"; Direction.Right -> "→"; null -> ""
                            },
                            fontSize = 22.sp, color = Accent, fontWeight = FontWeight.Bold,
                        )
                    }
                }
            }
        } else {
            Text("Enter the PIN.", color = Dim)
            Text(
                if (pin.isEmpty()) "–  –  –  –" else "●".repeat(pin.size).toList().joinToString("  "),
                fontSize = 28.sp,
            )
            NumberPad(
                focus,
                onDigit = { if (pin.size < 8) pin.add(it) },
                onDelete = { if (pin.isNotEmpty()) pin.removeAt(pin.lastIndex) else onCancel() },
                onDone = { if (pin.size >= 4) send() },
            )
            if (p.hasPassword) OutlinedButton(onClick = { usePassword = true }) { Text("Use password instead") }
        }
        error?.let { Text(it, color = Bad) }
        if (busy) Text("Signing in…", color = Dim)
    }
}

@Composable
private fun PasswordField(value: String, onChange: (String) -> Unit, focus: FocusRequester, onGo: () -> Unit) {
    var focused by remember { mutableStateOf(false) }
    BasicTextField(
        value = value,
        onValueChange = onChange,
        singleLine = true,
        visualTransformation = PasswordVisualTransformation(),
        textStyle = TextStyle(color = Color.White, fontSize = 22.sp),
        cursorBrush = SolidColor(Accent),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
        keyboardActions = KeyboardActions(onGo = { onGo() }),
        modifier = Modifier
            .width(420.dp)
            .focusRequester(focus)
            .onFocusChanged { focused = it.isFocused }
            .background(Panel2, CardShape)
            .border(2.dp, if (focused) Accent else Line, CardShape)
            .padding(horizontal = 18.dp, vertical = 14.dp),
    )
}

@Composable
private fun NumberPad(first: FocusRequester, onDigit: (Char) -> Unit, onDelete: () -> Unit, onDone: () -> Unit) {
    val rows = listOf("123", "456", "789", "⌫0✓")
    Column(
        Modifier.onPreviewKeyEvent { e ->
            // The remote's own digit keys work too.
            if (e.type == KeyEventType.KeyDown && e.key.nativeKeyCode in android.view.KeyEvent.KEYCODE_0..android.view.KeyEvent.KEYCODE_9) {
                onDigit('0' + (e.key.nativeKeyCode - android.view.KeyEvent.KEYCODE_0))
                true
            } else {
                false
            }
        },
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        rows.forEachIndexed { r, row ->
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                row.forEachIndexed { c, ch ->
                    val m = Modifier.width(72.dp).let { if (r == 0 && c == 0) it.focusRequester(first) else it }
                    when (ch) {
                        '⌫' -> OutlinedButton(onClick = onDelete, modifier = m) { Text("⌫") }
                        '✓' -> Button(onClick = onDone, modifier = m) { Text("OK") }
                        else -> OutlinedButton(onClick = { onDigit(ch) }, modifier = m) { Text("$ch") }
                    }
                }
            }
        }
    }
}
