package app.svala.tv.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.tv.material3.Button
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.Text
import kotlinx.coroutines.launch

/** First run (or a moved server): where is Svala? */
@Composable
fun ConnectScreen() {
    val app = LocalApp.current
    val scope = rememberCoroutineScope()
    var address by rememberSaveable { mutableStateOf(app.savedServer ?: "") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var focused by remember { mutableStateOf(false) }
    val field = remember { FocusRequester() }
    LaunchedEffect(Unit) { field.requestFocus() }

    fun go() {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            error = app.connect(address)
            busy = false
        }
    }

    Column(
        // Kept near the top: the on-screen keyboard covers the lower half.
        Modifier.fillMaxSize().padding(start = 64.dp, end = 64.dp, top = 72.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("Svala", style = MaterialTheme.typography.displaySmall)
        Text("Enter your Svala server's address, e.g. 192.168.1.20 or nas:8580.", color = Dim)
        BasicTextField(
            value = address,
            onValueChange = { address = it },
            singleLine = true,
            textStyle = TextStyle(color = Color.White, fontSize = 22.sp),
            cursorBrush = SolidColor(Accent),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
            keyboardActions = KeyboardActions(onGo = { go() }),
            modifier = Modifier
                .width(520.dp)
                .focusRequester(field)
                .onFocusChanged { focused = it.isFocused }
                .background(Color(0xFF1A1F2B), RoundedCornerShape(10.dp))
                .border(2.dp, if (focused) Accent else Color(0xFF2A3142), RoundedCornerShape(10.dp))
                .padding(horizontal = 18.dp, vertical = 14.dp),
        )
        Button(onClick = { go() }, enabled = !busy && address.isNotBlank()) {
            Text(if (busy) "Connecting…" else "Connect")
        }
        error?.let { Text(it, color = Color(0xFFFF8A80)) }
    }
}
