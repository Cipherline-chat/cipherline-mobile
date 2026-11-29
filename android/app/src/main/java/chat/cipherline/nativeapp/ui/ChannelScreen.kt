package chat.cipherline.nativeapp.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.getValue
import chat.cipherline.nativeapp.core.Core
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.ServerFfi

/** A server channel: the shared thread UI over the channel's decrypted history. */
@Composable
fun ChannelScreen(server: ServerFfi, channel: ChannelFfi, onBack: () -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("ChannelScreen")
    // Age-restricted and not confirmed by this account (desktop AgeGatePane): the gate replaces the whole channel and
    // nothing of it is fetched. Confirming flips the cached list (ServersChanged) and the thread takes its place.
    val mod = rememberChannelModeration(channel.channelId)
    if (mod?.ageGated ?: channel.ageGated) { AgeGateScreen(channel.name, onBack); return }
    // speed round: the channel's thread row comes from the prefetch seed when there is one; else one worker read (it was a core call in `remember {}` on the main thread).
    var thread by remember(channel.channelId) { mutableStateOf(ThreadPrefetch.take(channel.channelId)?.thread) }
    androidx.compose.runtime.LaunchedEffect(channel.channelId) {
        if (thread == null) {
            val t = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.channelThread(server.serverId, channel.channelId) }
            if (t == null) onBack() else thread = t
        }
    }
    val th = thread ?: return
    androidx.compose.runtime.CompositionLocalProvider(LocalEmojiServerId provides server.serverId) {
        ThreadScreen(th, serverId = server.serverId, serverName = server.name, onBack = onBack)
    }
}
