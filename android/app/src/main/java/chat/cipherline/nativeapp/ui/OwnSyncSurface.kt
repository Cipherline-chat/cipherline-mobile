package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

private val surfaceScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

/**
 * A screen that shows own-device data just opened: `"saves"` (a channel opened, the Pinned panel expanded) or `"gifs"` (the GIF
 * picker opened). Core pulls that one slot and keeps desktop's gap (30 s for saves). Fire-and-forget, off the UI thread.
 */
fun ownSyncSurface(surface: String) { surfaceScope.launch { runCatching { Core.engine.ownSyncSurface(surface) } } }
