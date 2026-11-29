package chat.cipherline.nativeapp.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.CoroutineScope

/**
 * A coroutine that exists only while the app is on screen (STARTED): cancelled when the activity stops, started afresh when it comes back.
 * A plain `LaunchedEffect { while (true) { delay(n); ... } }` keeps waking the CPU (and, for a request, the radio) for as long as the
 * process lives, including with the app backgrounded: composition stays alive while the activity is stopped. Use this for every
 * periodic loop that is only useful to a person looking at the screen (battery lane, 2026-11-18).
 */
@Composable
fun WhileStarted(key: Any? = Unit, block: suspend CoroutineScope.() -> Unit) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(key, lifecycle) { lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED, block) }
}
