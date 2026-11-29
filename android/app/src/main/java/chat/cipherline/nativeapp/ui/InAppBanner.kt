package chat.cipherline.nativeapp.ui

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.RingtoneManager
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Push
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow

/**
 * The in-app "new message" banner (N51/N19). A message for ANOTHER chat (or a friend request) that arrives while the
 * app is open is not a system notification (the core says `inApp`, never for the open chat); it slides down from the top,
 * names the chat and, per the Message preview setting, the sender and text. Tap opens it; swipe up or 5 s dismisses it.
 * The sound follows Notification sounds (desktop plays it while the window is focused), unless the phone is silent.
 */
object InAppBanner {
    data class Item(val key: String, val title: String, val body: String, val openId: String?, val seq: Long)

    val current = MutableStateFlow<Item?>(null)
    private var seq = 0L

    fun show(key: String, title: String, body: String, openId: String?) { current.value = Item(key, title, body, openId, ++seq) }
    /** The chat was read (here or elsewhere) or opened: its banner goes. */
    fun clear(key: String) { if (current.value?.key == key) current.value = null }

    /** The default notification sound, once, only when the ringer is normal. */
    fun playSound(context: Context) {
        runCatching {
            val am = context.getSystemService(AudioManager::class.java)
            if (am.ringerMode != AudioManager.RINGER_MODE_NORMAL) return
            val r = RingtoneManager.getRingtone(context.applicationContext, RingtoneManager.getDefaultUri(RingtoneManager.TYPE_NOTIFICATION)) ?: return
            r.audioAttributes = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_NOTIFICATION).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build()
            r.play()
            chat.cipherline.nativeapp.core.ClLog.i("ClInApp", "banner sound played")
        }
    }
}

@Composable
fun InAppBannerHost() {
    val item by InAppBanner.current.collectAsState()
    val context = androidx.compose.ui.platform.LocalContext.current
    var shown by remember { mutableStateOf<InAppBanner.Item?>(null) }
    if (item != null) shown = item
    LaunchedEffect(item?.seq) {
        val i = item ?: return@LaunchedEffect
        chat.cipherline.nativeapp.design.A11y.noticeDelay(context, 5_000)   // Accessibility → Pop-up duration (and the OS "Time to take action")
        if (InAppBanner.current.value?.seq == i.seq) InAppBanner.current.value = null
    }
    val s = shown ?: return
    Box(Modifier.fillMaxWidth().statusBarsPadding().padding(horizontal = 12.dp, vertical = 8.dp), contentAlignment = Alignment.TopCenter) {
        AnimatedVisibility(
            visible = item != null,
            enter = if (chat.cipherline.nativeapp.design.LocalReduceMotion.current) androidx.compose.animation.fadeIn(androidx.compose.animation.core.snap()) else slideInVertically { -it }, exit = if (chat.cipherline.nativeapp.design.LocalReduceMotion.current) androidx.compose.animation.fadeOut(androidx.compose.animation.core.snap()) else slideOutVertically { -it },
        ) {
            Column(
                Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(RoundedCornerShape(16.dp)).background(Cl.Colors.raise)
                    .pointerInput(s.seq) { detectVerticalDragGestures { _, drag -> if (drag < -8f) InAppBanner.current.value = null } }
                    .clickable { InAppBanner.current.value = null; Push.openRequests.value = s.openId }
                    .padding(horizontal = 16.dp, vertical = 10.dp)
                    .semantics {
                        contentDescription = if (s.openId == null) "${s.title}. ${s.body}" else "New message from ${s.title}. ${s.body}. Tap to open."
                        liveRegion = androidx.compose.ui.semantics.LiveRegionMode.Polite
                        customActions = listOf(androidx.compose.ui.semantics.CustomAccessibilityAction("Dismiss") { InAppBanner.current.value = null; true })
                    },
            ) {
                ClText(s.title, Cl.Roles.bodyStrong, maxLines = 1)
                if (s.body.isNotEmpty()) ClText(s.body, Cl.Roles.caption, ClTone.Secondary, maxLines = 2)
            }
        }
    }
}
