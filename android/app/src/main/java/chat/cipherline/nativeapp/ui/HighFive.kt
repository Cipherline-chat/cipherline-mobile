package chat.cipherline.nativeapp.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.delay
import org.json.JSONObject
import uniffi.cl_ffi.EngineEventFfi

/** Desktop `highFiveAgainLabel` (utils/profileExtras.ts): when the 24 h window reopens. */
fun highFiveAgainLabel(againAtMs: Long?, now: Long = System.currentTimeMillis()): String {
    val base = "You high-fived them today"
    if (againAtMs == null || againAtMs <= now) return "$base - try again tomorrow"
    val mins = Math.ceil((againAtMs - now) / 60_000.0).toLong()
    if (mins < 60) return "$base - try again in $mins minute${if (mins == 1L) "" else "s"}"
    val hours = Math.ceil(mins / 60.0).toLong()
    return "$base - try again in about $hours hour${if (hours == 1L) "" else "s"}"
}

/** `high_five_again_at` (ISO instant) as epoch ms, or null. */
fun highFiveAgainMs(iso: String?): Long? = iso?.takeIf { it.isNotBlank() && it != "null" }?.let { runCatching { java.time.Instant.parse(it).toEpochMilli() }.getOrNull() }

/**
 * A high five RECEIVED (desktop `HighFiveOverlay` + `useProfileMoments`): the server delivers `user:high_five` and stores nothing;
 * a small celebration slides in from the top for a moment, with a tap of haptics. Never under Do Not Disturb. The desktop
 * mascot overlay is a Home-deck piece (dropped on the phone), so this is a pill; under reduced motion it just appears.
 */
@Composable
fun HighFiveHost() {
    var from by remember { mutableStateOf<String?>(null) }
    var seq by remember { mutableStateOf(0) }
    val view = LocalView.current
    val reduce = chat.cipherline.nativeapp.design.LocalCelebrationReduced.current
    LaunchedEffect(Unit) {
        Core.events.collect { e ->
            if (e is EngineEventFfi.Live && e.name == "user:high_five") {
                val d = runCatching { JSONObject(e.dataJson) }.getOrNull() ?: return@collect
                if (d.optString("from_user_id").isBlank()) return@collect
                if (OwnStatus.cached().status == "dnd") return@collect
                from = d.optString("from_username").take(64).ifBlank { "Someone" }
                seq++
                runCatching { view.performHapticFeedback(if (android.os.Build.VERSION.SDK_INT >= 30) android.view.HapticFeedbackConstants.CONFIRM else android.view.HapticFeedbackConstants.CONTEXT_CLICK) }
            }
        }
    }
    LaunchedEffect(seq) { if (seq > 0) { delay(if (reduce) 1600 else 2600); from = null } }
    // Shown in the shared top slot (under the status bar, pushing the pages down) so it never covers a header button.
    val name = from
    androidx.compose.runtime.DisposableEffect(name) {
        TopBannerSlot.moment.value = name?.let { n ->
            {
                Box(Modifier.fillMaxWidth().padding(top = 6.dp, bottom = 4.dp), contentAlignment = Alignment.Center) {
                    Row(
                        Modifier.background(Cl.Colors.raise, RoundedCornerShape(24.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.5f), RoundedCornerShape(24.dp))
                            .padding(horizontal = 16.dp, vertical = 10.dp).semantics { liveRegion = LiveRegionMode.Polite },
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        ClIcon(ClIcons.Hand, 16.dp, Cl.Colors.glow)
                        ClText("High five from $n", Cl.Roles.bodyStrong)
                    }
                }
            }
        }
        onDispose { if (name != null) TopBannerSlot.moment.value = null }
    }
}
