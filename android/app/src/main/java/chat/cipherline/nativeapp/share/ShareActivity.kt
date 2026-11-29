package chat.cipherline.nativeapp.share

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.lifecycle.lifecycleScope
import chat.cipherline.nativeapp.MainActivity
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.PendingActions
import chat.cipherline.nativeapp.core.Push

/**
 * share-redo: the share target (`ACTION_SEND` / `ACTION_SEND_MULTIPLE`, and Direct Share via `res/xml/shortcuts.xml`). Owner
 * 2026-11-25: sharing from Photos used to open the whole app with a small dialog of the first 12 chats. This is its own translucent
 * activity over the app you are sharing from, in its own task: pick any chats / channels, send, and it finishes back to that app.
 * The app's navigation is never touched unless you tap "Open chat".
 */
class ShareActivity : ComponentActivity() {
    private var controller: ShareController? = null

    override fun onUserInteraction() {
        super.onUserInteraction()
        chat.cipherline.nativeapp.ui.ScreenLock.touch()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val input = ShareInput.from(this, intent)
        if (input == null) {
            android.widget.Toast.makeText(this, ShareCopy.NOTHING, android.widget.Toast.LENGTH_SHORT).show()
            finish()
            return
        }
        chat.cipherline.nativeapp.core.DeviceClass.init(this)
        // Like the app's own start: the database opens before the first frame (the theme and the lock state live in it). A problem is
        // shown by the sheet (the controller asks again and gets the same answer).
        if (!Core.isOpen && !chat.cipherline.nativeapp.core.RnMigration.pending(this)) runCatching { chat.cipherline.nativeapp.ui.StorageGuard.open(applicationContext) }
        if (Core.isOpen) {
            // Privacy → "Hide from screenshots & recordings" applies here too (this window shows your chat list).
            chat.cipherline.nativeapp.ui.applyScreenCaptureProtection(this, runCatching { Core.engine.setting(chat.cipherline.nativeapp.ui.SCREEN_CAPTURE_KEY) == "true" }.getOrDefault(false))
            chat.cipherline.nativeapp.ui.AppThemes.bootPanel(this)
        }
        enableEdgeToEdge(SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        val c = ShareController(applicationContext, input, lifecycleScope)
        controller = c
        c.start()
        setContent {
            chat.cipherline.nativeapp.design.ProvideA11y(Unit) {
                val avatars = remember {
                    chat.cipherline.nativeapp.design.AvatarLoader(
                        chat.cipherline.nativeapp.core.Avatars::cached,
                        chat.cipherline.nativeapp.core.Avatars::load,
                        chat.cipherline.nativeapp.core.Avatars.generation,
                    )
                }
                CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalAvatarLoader provides avatars) {
                    chat.cipherline.nativeapp.ui.AppThemeHost {
                        ShareSheet(c, onClose = { finish() }, onOpenApp = { openApp(null) }, onOpenChat = { openApp(it) })
                        // The app's Screen Lock covers the share sheet too (it shows your chats).
                        if (c.gate == ShareGate.Ready) chat.cipherline.nativeapp.ui.ScreenLockHost()
                    }
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        if (Core.isOpen && runCatching { Core.engine.isSignedIn() }.getOrDefault(false)) chat.cipherline.nativeapp.ui.ScreenLock.requestBiometric(this)
    }

    /** Into the app: a chat (through the notification trampoline, which owns navigation requests), or just the app. */
    private fun openApp(conversationId: String?) {
        val i = if (conversationId != null) PendingActions.intent(this).setAction(Intent.ACTION_VIEW).putExtra(Push.EXTRA_CONVERSATION, conversationId)
        else Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        startActivity(i)
        finish()
    }

    override fun finish() {
        controller?.cleanup()
        super.finish()
        // Back to the app you shared from, without the system's open/close slide on top of our own.
        @Suppress("DEPRECATION") overridePendingTransition(0, 0)
    }
}
