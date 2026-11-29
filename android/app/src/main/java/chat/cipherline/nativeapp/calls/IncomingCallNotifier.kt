package chat.cipherline.nativeapp.calls

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.Person
import chat.cipherline.nativeapp.MainActivity
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.PendingActions
import chat.cipherline.nativeapp.core.Push
import uniffi.cl_ffi.IncomingCallFfi

/**
 * The ringing notification: a CallStyle with Answer / Decline and a full-screen intent, so a locked
 * phone shows the incoming-call page. It names the caller (which the user's own device decrypted)
 * and nothing else. Answer opens the app (it needs the mic permission and the call page); Decline
 * is handled here without opening anything.
 */
object IncomingCallNotifier {
    private const val TAG = "incoming_call"
    private const val ID = 0xCA12
    const val EXTRA_ANSWER = "answer_call"
    const val EXTRA_DECLINE = "decline_call"

    /**
     * [blocking] = the caller is already on a background thread (the push wake): fetch the caller's picture first (≤ 1.5 s) and post once.
     * Otherwise (in the running app) the ring starts at once and the notification is posted from a worker with the picture; it is
     * dropped if the ring is already over by then.
     */
    fun show(context: Context, call: IncomingCallFfi, blocking: Boolean = false) {
        Push.ensureChannels(context)
        CallSounds.init(context)
        // In the app: the looping ring (call_sound.wav at the ring slider); the notification then
        // stays silent so it never rings twice. In the background the channel's sound still rings.
        // Do Not Disturb (owner 2026-11-25): no ring at all, and the notification goes out on the silent channel with no
        // sound and no vibration. The call still shows: full-screen intent, Answer / Decline.
        val dnd = CallDnd.active()
        val ringing = Push.foreground && CallSounds.startRing()
        // L-6: the lock-screen setting and "hide previews" apply to a call as they do to a message.
        val name = if (Push.callNameShown(context)) call.callerName ?: "Someone" else "Someone"
        // Full-screen intent: the main activity with NO extras (the ring is in-process state; nothing here is read from the intent).
        val open = Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        val full = PendingIntent.getActivity(context, 10, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        // Answer: through the non-exported trampoline (core/NotificationTrampoline.kt), which queues it until the app is unlocked.
        val answer = PendingIntent.getActivity(
            context, 11, PendingActions.intent(context) { putExtra(EXTRA_ANSWER, call.callId).putExtra(PendingActions.EXTRA_SHOW_CALL, true) },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val decline = PendingIntent.getBroadcast(
            context, 12, Intent(context, CallActionReceiver::class.java).putExtra(EXTRA_DECLINE, call.callId),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        // The caller's picture (Push.callerBitmap: same decrypt path as a message banner's avatar; initials when none). Hidden with the
        // name when the lock-screen setting hides who is calling.
        val shown = Push.callNameShown(context)
        fun post() {
            val pic = if (shown) Push.callerBitmap(context, call.callerUserId, name, 1_500) else null
            if (!blocking && !stillRinging(call.callId)) return
            val person = Person.Builder().setName(name).apply { pic?.let { setIcon(androidx.core.graphics.drawable.IconCompat.createWithBitmap(it)) } }.build()
            postNotification(context, call, person, pic, full, answer, decline, ringing, dnd)
        }
        if (blocking) post() else Thread { post() }.start()
    }

    private fun stillRinging(callId: String): Boolean =
        (CallManager.state.value as? CallManager.State.Ringing)?.call?.callId == callId || CallManager.waiting.value?.callId == callId

    private fun postNotification(context: Context, call: IncomingCallFfi, person: Person, pic: android.graphics.Bitmap?, full: PendingIntent, answer: PendingIntent, decline: PendingIntent, ringing: Boolean, dnd: Boolean) {
        val n = NotificationCompat.Builder(context, CallDnd.callChannel(dnd, "calls"))
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(0xFF25E0C8.toInt())
            .apply { pic?.let { setLargeIcon(it) } }
            .setStyle(NotificationCompat.CallStyle.forIncomingCall(person, decline, answer))
            .setContentText(if (call.isGroup) "Incoming group call" else "Incoming call")
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setPriority(NotificationCompat.PRIORITY_MAX)
            .setFullScreenIntent(full, true)
            .setVisibility(Push.callVisibility())
            .setPublicVersion(Push.callPublicVersion(context, CallDnd.callChannel(dnd, "calls"), if (call.isGroup) "Incoming group call" else "Incoming call"))
            .setOngoing(true)
            .setSilent(ringing || dnd)
            .apply { if (dnd) setVibrate(longArrayOf(0L)) }
            // The core stops the ring after 15 s; this is only the backstop.
            .setTimeoutAfter(45_000)
            .build()
        runCatching { NotificationManagerCompat.from(context).notify(TAG, ID, n) }
    }

    /** N9: "Missed call" — the ring timed out or the caller hung up while it rang. Names the caller (decrypted on this device) and nothing else; tap opens the chat. */
    fun missed(context: Context, call: IncomingCallFfi) = missed(context, call.conversationId, call.callId, call.callerName)

    /**
     * Also the path for a call that was NOT rung here (a computer of the owner was in use, or the app was killed): the server's missed-call record
     * (`Push.postMissedCalls`). Same id for the same call, so the two paths can never show it twice. Tag `missed_call:<conversation>` lets opening the chat take it down.
     */
    fun missed(context: Context, conversationId: String, callId: String, callerName: String?) {
        Push.ensureChannels(context)
        val open = PendingIntent.getActivity(
            context, 13, PendingActions.intent(context) { putExtra(Push.EXTRA_CONVERSATION, conversationId) },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        // Do Not Disturb: the missed-call notification is still posted (it is information) but makes no sound or vibration.
        val dnd = CallDnd.active()
        val n = NotificationCompat.Builder(context, "messages")
            .setSmallIcon(R.drawable.ic_notification).setColor(0xFF25E0C8.toInt())
            .setSilent(dnd)
            .apply { if (dnd) setVibrate(longArrayOf(0L)) }
            .setContentTitle("Missed call").setContentText(if (Push.callNameShown(context)) callerName ?: "Someone" else "Someone")
            .setVisibility(Push.callVisibility())
            .setPublicVersion(Push.callPublicVersion(context, "messages", "Missed call"))
            .setCategory(NotificationCompat.CATEGORY_MISSED_CALL)
            .setOnlyAlertOnce(true)
            .setAutoCancel(true).setContentIntent(open).build()
        runCatching { NotificationManagerCompat.from(context).notify("missed_call:$conversationId", callId.hashCode(), n) }
    }

    fun cancel(context: Context) { CallSounds.stopRing(); NotificationManagerCompat.from(context).cancel(TAG, ID) }
}

class CallActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        // Ongoing-call notification actions (N3): Mute / Hang up, from the shade or the lock screen.
        if (intent.getBooleanExtra(CallService.EXTRA_TOGGLE_MUTE, false)) {
            (CallManager.state.value as? CallManager.State.InCall)?.let {
                val want = !it.room.micOn.value
                if (CallLockPolicy.micChangeAllowed(want, chat.cipherline.nativeapp.ui.ScreenLock.isLocked())) CallManager.setMic(want)
            }
            return
        }
        if (intent.getBooleanExtra(CallService.EXTRA_LEAVE, false)) { CallManager.leave(); return }
        val id = intent.getStringExtra(IncomingCallNotifier.EXTRA_DECLINE) ?: return
        IncomingCallNotifier.cancel(context)
        val pending = goAsync()
        Thread {
            // Decline tells the server (POST /calls/:id/decline) so this account's OTHER devices stop ringing (`call:declined_elsewhere`);
            // the caller is not told (owner decision). The ring is dismissed here even if the request fails.
            runCatching { Core.open(context.applicationContext); kotlinx.coroutines.runBlocking { Core.engine.callDecline(id) } }
                .onFailure { runCatching { Core.engine.callDismiss(id) } }
            pending.finish()
        }.start()
    }
}
