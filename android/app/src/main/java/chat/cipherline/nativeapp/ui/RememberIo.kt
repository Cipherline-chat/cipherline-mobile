package chat.cipherline.nativeapp.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * An engine read for composition WITHOUT a main-thread FFI call: `load` runs on [Dispatchers.IO]; the result is null until the
 * first load finishes. `reset` identifies WHAT is shown (a conversation id: changing it drops the old value); `refresh` keys
 * re-run the load but keep showing the previous value until the new one arrives (no flicker on a version bump).
 * Audit rule (docs/handoff/perf-clean.md): nothing in composition or an event collector calls `Core.engine.*` directly;
 * use this, `withContext(Dispatchers.IO)`, or a cached value (`Core.me`).
 */
@Composable
fun <T : Any> rememberIo(reset: Any?, vararg refresh: Any?, load: () -> T?): T? {
    var value by remember(reset) { mutableStateOf<T?>(null) }
    LaunchedEffect(reset, *refresh) { value = withContext(Dispatchers.IO) { runCatching(load).getOrNull() } ?: value }
    return value
}

/**
 * Like [rememberIo] for a result that may legitimately be null (a trigger that is no longer there): the value follows the LAST load,
 * null included, and is null until the first load finishes. For per-keystroke lookups (the `@` / `#` / `:` pickers): the engine
 * call runs on IO, so typing never waits on it.
 */
@Composable
fun <T> rememberIoKeyed(vararg keys: Any?, load: () -> T?): T? {
    var value by remember { mutableStateOf<T?>(null) }
    LaunchedEffect(*keys) { value = withContext(Dispatchers.IO) { runCatching(load).getOrNull() } }
    return value
}
