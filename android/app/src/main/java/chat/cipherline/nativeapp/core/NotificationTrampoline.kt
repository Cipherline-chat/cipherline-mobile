package chat.cipherline.nativeapp.core

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import chat.cipherline.nativeapp.MainActivity
import kotlinx.coroutines.flow.MutableStateFlow

/**
 * Where notification taps land (security review L-2). `MainActivity` is exported (it has to be: launcher, deep links, share
 * target), and it used to honour `conversation_id`, `message_id`, `answer_call` and `show_call` extras, so any app, or a browser
 * `intent:` URL, could navigate the app to a conversation or make it answer a ringing call. Now MainActivity reads none of
 * them. Every notification / shortcut / Answer PendingIntent targets THIS activity instead: it is not exported, so only this
 * app (and the PendingIntents it handed to the system) can start it. It turns the extras into in-process state and brings the
 * main activity forward with a plain intent.
 */
class NotificationTrampoline : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        PendingActions.apply(intent)
        startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP))
        finish()
    }
}

/** Notification-originated requests, held in process until the UI can honour them (never while the Screen Lock is up). */
object PendingActions {
    /** Answer from the ringing notification: the call id; the app root accepts it once it is unlocked. */
    val answer = MutableStateFlow<String?>(null)

    const val EXTRA_SHOW_CALL = "show_call"

    fun apply(intent: Intent?) {
        intent ?: return
        intent.getStringExtra(Push.EXTRA_CONVERSATION)?.let { conv ->
            intent.getStringExtra(Push.EXTRA_MESSAGE)?.let { Push.jumpRequest.value = conv to it }
            Push.openRequests.value = conv
        }
        intent.getStringExtra(chat.cipherline.nativeapp.calls.IncomingCallNotifier.EXTRA_ANSWER)?.let { answer.value = it }
        if (intent.getBooleanExtra(EXTRA_SHOW_CALL, false)) chat.cipherline.nativeapp.calls.CallManager.minimized.value = false
        // A recovery "Security alert" tapped: open its review (near-android-3; nothing reads it with the near flag off).
        if (intent.getBooleanExtra(EXTRA_SECURITY, false)) securityReview.value = true
    }

    const val EXTRA_SECURITY = "security_alert"
    val securityReview = MutableStateFlow(false)

    /** An explicit-component intent for a notification / shortcut: [extras] are applied by the trampoline, not read by MainActivity. */
    fun intent(context: Context, block: Intent.() -> Unit = {}): Intent =
        Intent(context, NotificationTrampoline::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP).apply(block)
}
