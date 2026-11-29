package chat.cipherline.nativeapp.core

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import chat.cipherline.nativeapp.MainActivity
import chat.cipherline.nativeapp.R
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.cl_ffi.NotificationFfi
import java.time.LocalDateTime

/**
 * Notifications. The server only ever sends content-free wake-ups through FCM
 * (`{t: wake|call|call_end|approval}`): the app wakes, pulls and decrypts like it does in the
 * foreground, then builds its own notification from the decrypted messages. Google never sees a
 * name or a word of a message.
 *
 * The rules are desktop's (`useNotificationDispatch` + `resolveNotification` + `computeDnd`):
 * master switch, message preview (full / sender only / hidden), sounds, do-not-disturb (manual
 * and scheduled, keywords break through when allowed), and no banner for the conversation you're
 * looking at or, by default, while the app is open.
 */
object Push {
    // Per-type Android channels, so each can be tuned (sound, vibration, importance, lock screen,
    // app-icon badge) in system settings: Messages, Mentions, Friend requests, Calls, System.
    const val CH_MESSAGES = "messages"
    const val CH_MENTIONS = "mentions"
    const val CH_FRIENDS = "friend_requests"
    const val CH_CALLS = "calls"
    /** Also the FCM default channel (manifest): server-sent notices such as a device approval. */
    const val CH_SYSTEM = "system"
    private const val GROUP_MESSAGES = "chat.cipherline.app.MESSAGES"
    /** Server-channel banners stack per server: `GROUP_SERVER` + the server id. */
    private const val GROUP_SERVER = "chat.cipherline.app.SERVER:"
    private const val ID_SUMMARY = 3
    const val EXTRA_CONVERSATION = "conversation_id"
    const val EXTRA_REPLY = "reply_text"
    /** `openRequests` value that lands on the Friends page (a friend-request banner). */
    const val OPEN_FRIENDS = "open:friends"
    private const val ACTION_MARK_READ = "chat.cipherline.app.MARK_READ"
    private const val ACTION_MUTE = "chat.cipherline.app.MUTE"
    const val EXTRA_MESSAGE = "message_id"

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /** Whether an activity is visible (MainActivity onStart/onStop). */
    @Volatile var foreground = false
        set(v) { field = v; if (v) chat.cipherline.nativeapp.ui.PerfLog.resume() else chat.cipherline.nativeapp.ui.PerfLog.pause() }
    /** The conversation on screen, if any (ThreadScreen). */
    @Volatile var activeConversation: String? = null
    /** A notification was tapped: the app opens this conversation. */
    val openRequests = MutableStateFlow<String?>(null)
    /** A tapped banner's target: (conversation or channel id, local message id). The open thread scrolls to it and highlights it. */
    val jumpRequest = MutableStateFlow<Pair<String, String>?>(null)

    private fun setting(key: String): String? = runCatching { Core.engine.setting(key) }.getOrNull()
    private fun on(key: String, default: Boolean) = setting(key)?.let { it == "true" } ?: default

    fun ensureChannels(context: Context) {
        if (Build.VERSION.SDK_INT < 26) return
        val nm = context.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CH_MESSAGES, "Messages", NotificationManager.IMPORTANCE_HIGH).apply {
            description = "Direct messages, group chats and server channels"
        })
        nm.createNotificationChannel(NotificationChannel(CH_MENTIONS, "Mentions", NotificationManager.IMPORTANCE_HIGH).apply {
            description = "@mentions and your keywords. Give this its own sound, or let it through Android's Do Not Disturb."
        })
        nm.createNotificationChannel(NotificationChannel(CH_FRIENDS, "Friend requests", NotificationManager.IMPORTANCE_DEFAULT).apply {
            description = "Someone sent you a friend request"
        })
        nm.createNotificationChannel(NotificationChannel(CH_CALLS, "Calls", NotificationManager.IMPORTANCE_HIGH).apply {
            description = "Incoming calls"
        })
        // Do Not Disturb calls (owner 2026-11-25): same importance so the call still pops up / takes the lock screen, but no
        // sound and no vibration at the channel level.
        nm.createNotificationChannel(NotificationChannel(chat.cipherline.nativeapp.calls.CallDnd.CHANNEL_SILENT, "Calls (Do Not Disturb)", NotificationManager.IMPORTANCE_HIGH).apply {
            description = "Incoming calls while your status is Do Not Disturb: shown, never audible"
            setSound(null, null); enableVibration(false); vibrationPattern = null
        })
        nm.createNotificationChannel(NotificationChannel(CH_SYSTEM, "System", NotificationManager.IMPORTANCE_DEFAULT).apply {
            description = "Account and device notices, like a new device asking to sign in"
        })
    }

    /** What the core needs to know about the moment (desktop's window focus / call / local time). */
    private fun alertContext(): uniffi.cl_ffi.AlertContextFfi {
        val now = LocalDateTime.now()
        val st = chat.cipherline.nativeapp.calls.CallManager.state.value
        return uniffi.cl_ffi.AlertContextFfi(
            foreground = foreground,
            activeConversation = activeConversation,
            inCall = st is chat.cipherline.nativeapp.calls.CallManager.State.InCall || st is chat.cipherline.nativeapp.calls.CallManager.State.Securing,
            // A phone only watches screen shares, so the "while sharing" trigger can't fire here.
            screensharing = false,
            minuteOfDay = (now.hour * 60 + now.minute).toUInt(),
            dayOfWeek = (now.dayOfWeek.value % 7).toUInt(),
        )
    }

    /**
     * "Hide content" must hold even when Android itself is set to show sensitive content on the lock
     * screen (its default), so a message that arrives while the phone is locked is posted with generic
     * text ("Cipherline / New message", no sender, no reply) and filled in when the phone is unlocked.
     */
    private fun hideOnLock(context: Context): Boolean {
        if (lockScreenMode() != "hide") return false
        val km = context.getSystemService(android.app.KeyguardManager::class.java) ?: return false
        return km.isKeyguardLocked || km.isDeviceLocked
    }

    /** Conversations whose banner was posted generic because the phone was locked. */
    private val lockedPosted = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()
    @Volatile private var unlockWatching = false

    /** Unlocked: show the real content for everything that was held generic. */
    private fun watchUnlock(context: Context) {
        if (unlockWatching) return
        unlockWatching = true
        val app = context.applicationContext
        // Two signals, either of which is enough (the first one to run empties the list): the keyguard
        // listener (Android 13+) and the USER_PRESENT broadcast.
        if (Build.VERSION.SDK_INT >= 33) runCatching {
            app.getSystemService(android.app.KeyguardManager::class.java).addKeyguardLockedStateListener(app.mainExecutor) { locked ->
                if (!locked) repostUnlocked(app)
            }
        }
        runCatching {
            ContextCompat.registerReceiver(app, object : BroadcastReceiver() {
                override fun onReceive(c: Context, i: Intent) = repostUnlocked(app)
            }, android.content.IntentFilter(Intent.ACTION_USER_PRESENT), ContextCompat.RECEIVER_EXPORTED)   // USER_PRESENT is a protected system broadcast: only the system can send it
        }
    }

    private fun repostUnlocked(app: Context) {
        val ids = lockedPosted.toList()
        lockedPosted.clear()
        chat.cipherline.nativeapp.core.ClLog.i("ClPush", "unlocked: ${ids.size} held generic, ${ids.count { lastShown.containsKey(it) }} known")
        if (ids.isEmpty()) return
        scope.launch {
            val nm = NotificationManagerCompat.from(app)
            // Unlocked now, whatever KeyguardManager still reports for a moment.
            for (id in ids) lastShown[id]?.let { n ->
                try { nm.notify(id, ID_MESSAGE, build(app, n, alert = false, unlocked = true)) }
                catch (e: Throwable) { chat.cipherline.nativeapp.core.ClLog.w("ClPush", "repost after unlock failed", e) }
            }
            refreshSummary(app)
        }
    }

    /**
     * "On the lock screen": `show` | `hide` | `none`. The setting is stored only when a person picks a value; an explicit choice is always kept. With NO stored
     * value it follows Screen Lock (owner decision 2026-11-27, B4): `hide` (generic "New message", no sender, no picture, no image) while Screen Lock is on,
     * `show` while it is off. The iOS app and its Notification Service Extension apply the same rule (`NsePlan.lockMode`).
     */
    fun lockScreenMode(): String { val stored = setting("notif.lock_screen"); return LockScreenRule.mode(stored, stored == null && screenLockOn()) }

    /** Fails CLOSED: a lock record that cannot be read counts as on, so the banner hides. */
    private fun screenLockOn(): Boolean = runCatching { chat.cipherline.nativeapp.ui.ScreenLock.current().enabled }.getOrDefault(true)

    private fun lockVisibility(): Int = when (lockScreenMode()) {
        "show" -> NotificationCompat.VISIBILITY_PUBLIC
        "none" -> NotificationCompat.VISIBILITY_SECRET
        else -> NotificationCompat.VISIBILITY_PRIVATE
    }

    /** L-6: the same lock-screen visibility the message banners use, for the call notifications. */
    fun callVisibility(): Int = lockVisibility()

    /** L-6: a call's caller / call name is shown only when previews are not hidden; the lock-screen version never carries it unless the person chose "show". */
    fun callNameShown(context: Context): Boolean = (setting("notif.show_preview") ?: "full") != "hidden" && !hideOnLock(context)   // Hide content holds even when Android shows sensitive content on the lock screen (its default)

    /** The generic version the lock screen draws when the person chose Hide content / Don't show (so a call never names anyone there). */
    fun callPublicVersion(context: Context, channel: String, text: String): android.app.Notification =
        NotificationCompat.Builder(context, channel).setSmallIcon(R.drawable.ic_notification).setColor(0xFF25E0C8.toInt()).setContentTitle("Cipherline").setContentText(text).build()

    /** L-6: with the in-app Screen Lock on, the banner's Reply / Mark as read / Mute need the phone unlocked first (Android 12+; older versions ignore it). */
    fun authRequired(): Boolean = runCatching { chat.cipherline.nativeapp.ui.ScreenLock.current().enabled }.getOrDefault(false)

    fun permitted(context: Context) = Build.VERSION.SDK_INT < 33 ||
        ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    /**
     * Give the server this phone's FCM token, or take it away when notifications are off — the
     * server then stops waking the phone at all (desktop: the master switch).
     */
    fun syncToken(context: Context) {
        if (!runCatching { Core.engine.isSignedIn() }.getOrDefault(false)) return
        val wanted = on("notif.enabled", true) && permitted(context)
        if (!wanted) {
            scope.launch { runCatching { Core.engine.clearPushToken() } }
            return
        }
        FirebaseMessaging.getInstance().token.addOnSuccessListener { token ->
            scope.launch { runCatching { Core.engine.registerPushToken("fcm", token) } }
        }
    }

    /** New FCM token (first install, restore, Google rotated it). */
    fun onNewToken(context: Context, token: String) {
        if (runCatching { Core.open(context.applicationContext) }.isFailure) return
        if (!Core.engine.isSignedIn() || !on("notif.enabled", true)) return
        scope.launch { runCatching { Core.engine.registerPushToken("fcm", token) } }
    }

    /** Sign-out / account switch: takes every banner down. (It does NOT stop wake-ups: the core's sign-out clears the push token.) */
    fun signedOut(context: Context) {
        NotificationManagerCompat.from(context).cancelAll()
    }

    /** The user read a conversation (here or on another device): its banner goes away. */
    fun dismiss(context: Context, conversationId: String) {
        chat.cipherline.nativeapp.ui.InAppBanner.clear(conversationId)
        lastShown.remove(conversationId)
        keepBanner.remove(conversationId)
        NotificationManagerCompat.from(context).cancel(conversationId, ID_MESSAGE)
        // A "Missed call" for this chat is seen once the chat is open.
        runCatching {
            for (sbn in context.getSystemService(NotificationManager::class.java).activeNotifications) {
                if (sbn.tag == "missed_call:$conversationId") NotificationManagerCompat.from(context).cancel(sbn.tag, sbn.id)
            }
        }
        refreshSummary(context)
    }

    /** Messages arrived over the socket while the app is open. */
    fun onForegroundMessages(context: Context) {
        post(context, Core.engine.takeNotifications())
        postFriendRequests(context)
        pruneRead(context)
    }

    /**
     * New incoming friend requests (desktop: a sound and the Friends dot). Same gates as message
     * banners (enabled, permission, app open, Do Not Disturb); the preview setting decides whether
     * the requester is named. One banner per requester, opening the Friends page.
     */
    fun postFriendRequests(context: Context) {
        // A request that was answered (here or on another device) no longer needs its banner.
        runCatching {
            val incoming = Core.engine.friends()?.incoming?.map { it.userId }?.toSet() ?: return@runCatching
            val nm = NotificationManagerCompat.from(context)
            for (sbn in context.getSystemService(NotificationManager::class.java).activeNotifications) {
                val tag = sbn.tag ?: continue
                if (sbn.id == ID_MESSAGE && tag.startsWith("friend:") && tag.removePrefix("friend:") !in incoming) nm.cancel(tag, ID_MESSAGE)
            }
        }
        val notices = runCatching { Core.engine.takeFriendNotices() }.getOrDefault(emptyList())
        val accepted = runCatching { Core.engine.takeFriendAcceptedNotices() }.getOrDefault(emptyList())
        if ((notices.isEmpty() && accepted.isEmpty()) || !permitted(context)) return
        postFriendBanners(context, notices, accepted)
    }

    private fun postFriendBanners(context: Context, notices: List<uniffi.cl_ffi.FriendNoticeFfi>, accepted: List<uniffi.cl_ffi.FriendNoticeFfi>) {
        val nm = NotificationManagerCompat.from(context)
        val named = (setting("notif.show_preview") ?: "full") != "hidden" && !hideOnLock(context)
        for (n in notices) {
            // Same gates as a message (master switch, app open, Do Not Disturb).
            val d = Core.engine.notifAlert("friend:${n.userId}", false, alertContext())
            if (!d.show && d.inApp) {
                chat.cipherline.nativeapp.ui.InAppBanner.show("friend:${n.userId}", "Friend request", if (named) "${n.username} sent you a friend request" else "You have a new friend request", OPEN_FRIENDS)
                if (d.sound) chat.cipherline.nativeapp.ui.InAppBanner.playSound(context)
                continue
            }
            if (!d.show) continue
            val b = NotificationCompat.Builder(context, CH_FRIENDS)
                .setSmallIcon(R.drawable.ic_notification)
                .setColor(0xFF25E0C8.toInt())
                .setCategory(NotificationCompat.CATEGORY_SOCIAL)
                .setPriority(NotificationCompat.PRIORITY_DEFAULT)
                .setAutoCancel(true)
                .setSilent(!d.sound)
                .setContentTitle("Friend request")
                .setContentText(if (named) "${n.username} sent you a friend request" else "You have a new friend request")
                .setVisibility(lockVisibility())
                .setPublicVersion(NotificationCompat.Builder(context, CH_FRIENDS).setSmallIcon(R.drawable.ic_notification)
                    .setContentTitle("Cipherline").setContentText("Friend request").build())
                .setContentIntent(openIntent(context, OPEN_FRIENDS))
            runCatching { nm.notify("friend:${n.userId}", ID_MESSAGE, b.build()) }
        }
        for (n in accepted) {
            val d = Core.engine.notifAlert("friend-accepted:${n.userId}", false, alertContext())
            if (!d.show && d.inApp) {
                chat.cipherline.nativeapp.ui.InAppBanner.show("friend-accepted:${n.userId}", "Friend request accepted", if (named) "${n.username} accepted your friend request" else "Someone accepted your friend request", OPEN_FRIENDS)
                if (d.sound) chat.cipherline.nativeapp.ui.InAppBanner.playSound(context)
                continue
            }
            if (!d.show) continue
            val b = NotificationCompat.Builder(context, CH_FRIENDS)
                .setSmallIcon(R.drawable.ic_notification).setColor(0xFF25E0C8.toInt())
                .setCategory(NotificationCompat.CATEGORY_SOCIAL).setPriority(NotificationCompat.PRIORITY_DEFAULT)
                .setAutoCancel(true).setSilent(!d.sound)
                .setContentTitle("Friend request accepted")
                .setContentText(if (named) "${n.username} accepted your friend request" else "Someone accepted your friend request")
                .setVisibility(lockVisibility())
                .setPublicVersion(NotificationCompat.Builder(context, CH_FRIENDS).setSmallIcon(R.drawable.ic_notification)
                    .setContentTitle("Cipherline").setContentText("Friend request accepted").build())
                .setContentIntent(openIntent(context, OPEN_FRIENDS))
            runCatching { nm.notify("friend-accepted:${n.userId}", ID_MESSAGE, b.build()) }
        }
    }

    /**
     * The rules (core `notify_rules.rs`, desktop's `resolveNotification` + `computeDnd`): master
     * switch, app open, the conversation on screen, Do Not Disturb (manual, schedule, in a call,
     * status, with the @mention exception). The chat's own level and whole-word keywords were
     * applied when the core built [items].
     */
    fun post(context: Context, items: List<NotificationFfi>) {
        if (items.isEmpty() || !permitted(context)) return
        val nm = NotificationManagerCompat.from(context)
        val ctx = alertContext()
        for (n in items) {
            val d = Core.engine.notifAlert(n.conversationId, n.isMention, ctx)
            // App open, another chat: no system notification, but the in-app banner and sound (desktop plays the
            // sound while focused; the open chat never gets either).
            if (!d.show && d.inApp) { inAppFor(context, n, d.sound); continue }
            if (!d.show) {
                // A reaction in the DM you are looking at: not shown, and not left unread either.
                if (ReactionBanner.markSeenWhenOpen(n.reactionOnly, d.show, d.inApp, d.reason)) runCatching { Core.engine.markRead(n.conversationId) }
                continue
            }
            // late-notif: read (here or on another device) since this pass built `items`: nothing to announce.
            if (!runCatching { Core.engine.stillUnread(n.conversationId) }.getOrDefault(true)) continue
            keepBanner.remove(n.conversationId)
            runCatching { nm.notify(n.conversationId, ID_MESSAGE, build(context, n, alert = d.sound)) }
            // wake-cost (dev stack only): when each message was announced, by its random local id (no content, no names), for the delivery table.
            if (chat.cipherline.nativeapp.BuildConfig.IS_DEV) ClLog.i("CLNOTIF", "posted ids=" + n.lines.joinToString(",") { it.messageId })
        }
        refreshSummary(context)
    }

    /** The in-app banner for one chat's newest message, worded by the Message preview setting like a system one. */
    private fun inAppFor(context: Context, n: NotificationFfi, sound: Boolean) {
        val preview = setting("notif.show_preview") ?: "full"
        val place = n.serverId?.let { "#${n.channelName} · ${n.serverName}" }
        val last = n.lines.lastOrNull()
        val (title, body) = when (preview) {
            "hidden" -> "Cipherline" to ReactionBanner.hiddenBody(n.reactionOnly)
            "sender_only" -> "Cipherline" to n.title
            else -> (place ?: n.title) to (last?.let { if (n.isGroup || place != null) "${it.authorName}: ${it.text}" else it.text } ?: n.body)
        }
        chat.cipherline.nativeapp.ui.InAppBanner.show(n.conversationId, title, body, n.conversationId)
        if (sound) chat.cipherline.nativeapp.ui.InAppBanner.playSound(context)
    }

    /**
     * Two or more chats waiting: one summary row groups them under Cipherline (generic text, so
     * it never leaks a preview). Android also bundles by itself past four.
     */
    private fun refreshSummary(context: Context) {
        runCatching {
            val nm = NotificationManagerCompat.from(context)
            val system = context.getSystemService(NotificationManager::class.java)
            val active = system.activeNotifications.filter { it.id == ID_MESSAGE }
            val kids = active.count { it.notification.group == GROUP_MESSAGES }
            if (kids < 2 || !permitted(context)) { nm.cancel(ID_SUMMARY); return@runCatching }
            val unread = Core.engine.appBadgeCount().toInt()
            nm.notify(ID_SUMMARY, NotificationCompat.Builder(context, CH_MESSAGES)
                .setSmallIcon(R.drawable.ic_notification).setColor(0xFF25E0C8.toInt())
                .setContentTitle("Cipherline").setContentText("$kids chats with new messages")
                .setNumber(unread)
                .setGroup(GROUP_MESSAGES).setGroupSummary(true)
                .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)
                .setAutoCancel(true).setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                .setPublicVersion(NotificationCompat.Builder(context, CH_MESSAGES).setSmallIcon(R.drawable.ic_notification)
                    .setContentTitle("Cipherline").setContentText("New messages").build())
                .setContentIntent(openIntent(context, null)).build())
        }
        refreshServerSummaries(context)
    }

    /**
     * Server-channel banners stack per server: two or more channels of one server waiting get a summary
     * row named after the server (only the full-preview banners are in a server group, so the name never
     * leaks past the user's "message preview" choice). A server group down to one banner loses its summary.
     */
    private fun refreshServerSummaries(context: Context) {
        runCatching {
            val nm = NotificationManagerCompat.from(context)
            val system = context.getSystemService(NotificationManager::class.java)
            val active = system.activeNotifications
            val byServer = active.filter { it.id == ID_MESSAGE && it.notification.group?.startsWith(GROUP_SERVER) == true }
                .groupBy { it.notification.group!!.removePrefix(GROUP_SERVER) }
            for (sbn in active) {
                val tag = sbn.tag ?: continue
                if (sbn.id == ID_SUMMARY && tag.startsWith("srv-summary:") && (byServer[tag.removePrefix("srv-summary:")]?.size ?: 0) < 2) nm.cancel(tag, ID_SUMMARY)
            }
            if (!permitted(context)) return
            for ((sid, kids) in byServer) {
                if (kids.size < 2) continue
                val name = Core.engine.servers()?.firstOrNull { it.serverId == sid }?.name ?: "Server"
                val unread = kids.sumOf { (it.notification.number).coerceAtLeast(0) }
                nm.notify("srv-summary:$sid", ID_SUMMARY, NotificationCompat.Builder(context, CH_MESSAGES)
                    .setSmallIcon(R.drawable.ic_notification).setColor(0xFF25E0C8.toInt())
                    .setContentTitle(name).setContentText("${kids.size} channels with new messages")
                    .setSubText(name)
                    .setNumber(unread)
                    .setGroup(GROUP_SERVER + sid).setGroupSummary(true)
                    .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)
                    .setAutoCancel(true).setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                    .setPublicVersion(NotificationCompat.Builder(context, CH_MESSAGES).setSmallIcon(R.drawable.ic_notification)
                        .setContentTitle("Cipherline").setContentText("New messages").build())
                    .setContentIntent(openIntent(context, null)).build())
            }
        }
    }

    /**
     * A conversation or channel was read somewhere else (another device, or this phone's thread): take its
     * banner down. Called when the core's lists change; a banner survives only while the core still counts
     * something unread behind it.
     */
    fun pruneRead(context: Context) {
        runCatching {
            val system = context.getSystemService(NotificationManager::class.java)
            val nm = NotificationManagerCompat.from(context)
            var changed = false
            for (sbn in system.activeNotifications) {
                val tag = sbn.tag ?: continue
                if (sbn.id != ID_MESSAGE || tag.startsWith("friend") || tag.startsWith("test:") || tag.startsWith("missed_call")) continue
                // A banner that carries "Not sent yet" stays until the person acts on it, read or not.
                if (tag !in keepBanner && !Core.engine.stillUnread(tag)) { nm.cancel(tag, ID_MESSAGE); lastShown.remove(tag); changed = true }
            }
            if (changed) refreshSummary(context)
        }
    }

    /**
     * One notification per conversation, replaced as messages arrive (desktop's stable
     * `notif_<conv>` toast id). Message preview decides what it may say:
     *  - Full message: a conversation notification — the unread messages, each with its sender's
     *    name and profile picture (Show profile pictures; friends and you only, desktop's gate),
     *    and an inline Reply (Quick reply).
     *  - Sender name only: "Cipherline" / who wrote. - Hidden: "Cipherline" / "New message".
     */
    private fun build(context: Context, n: NotificationFfi, alert: Boolean, extra: NotificationCompat.MessagingStyle.Message? = null, unlocked: Boolean = false): android.app.Notification {
        val forcedGeneric = !unlocked && hideOnLock(context)
        val preview = if (forcedGeneric) "hidden" else setting("notif.show_preview") ?: "full"
        chat.cipherline.nativeapp.core.ClLog.i("ClPush", "build ${n.conversationId.take(8)} generic=$forcedGeneric unlocked=$unlocked")
        if (forcedGeneric) { lockedPosted.add(n.conversationId); watchUnlock(context) } else lockedPosted.remove(n.conversationId)
        lastShown[n.conversationId] = n
        val sounds = on("notif.sounds_enabled", true)
        val b = NotificationCompat.Builder(context, if (n.isMention) CH_MENTIONS else CH_MESSAGES)
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(0xFF25E0C8.toInt())
            // The number follows the user's badge rules (loud unread, mentions only, muted...).
            .setNumber(n.badge.toInt())
            .setBadgeIconType(if (n.badge == 0u) NotificationCompat.BADGE_ICON_NONE else NotificationCompat.BADGE_ICON_SMALL)
            .setGroup(GROUP_MESSAGES)
            .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setShowWhen(n.serverId == null)   // a server banner's header needs the room for the server name
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setAutoCancel(true)
            .setSilent(!sounds || !alert)
            .setOnlyAlertOnce(!alert)
            .setContentIntent(openIntent(context, n.conversationId.takeUnless { it.startsWith("test:") }, n.lines.firstOrNull()?.messageId?.takeIf { it.isNotEmpty() }))
        if (preview != "full") {
            addReadAndMute(context, b, n)
            val (title, body) = if (preview == "sender_only") "Cipherline" to n.title else "Cipherline" to ReactionBanner.hiddenBody(n.reactionOnly)
            return b.setContentTitle(title).setContentText(body).setVisibility(if (lockVisibility() == NotificationCompat.VISIBILITY_SECRET) NotificationCompat.VISIBILITY_SECRET else NotificationCompat.VISIBILITY_PUBLIC).build()
        }
        val pictures = on("notif.show_sender_avatar", true)
        val place = n.serverId?.let { "#${n.channelName} · ${n.serverName}" }
        beginNetBudget()
        val people = HashMap<String, androidx.core.app.Person>()
        // Layout "b" (default for server banners): the server name is the title (short enough for the expanded header),
        // and every line's sender reads "Sage · #general" (full width in the expanded view).
        val serverTitle = place != null && devLayout() != "a"
        fun line(name: String) = if (serverTitle) "$name · #${n.channelName}" else name
        fun person(id: String?, name: String): androidx.core.app.Person {
            val key = id ?: name
            return people.getOrPut(key) {
                val p = androidx.core.app.Person.Builder().setName(line(name)).setKey(key)
                // Their picture, or the app's own fallback (initials on their palette colour). A server
                // member's picture shows even when they are not a friend (see avatarBitmap).
                val icon = (if (pictures && id != null) avatarIcon(id, anyone = place != null) else null)
                    ?: androidx.core.graphics.drawable.IconCompat.createWithBitmap(initialsBitmap(context, id ?: name, name))
                p.setIcon(icon)
                p.build()
            }
        }
        val me = androidx.core.app.Person.Builder().setName("You").setKey("me").build()
        val lines = n.lines.ifEmpty { listOf(uniffi.cl_ffi.NotificationLineFfi(n.senderUserId, n.title, n.body, System.currentTimeMillis(), "", null)) }
        val last = lines.last()
        // A server banner leads with the sender (their picture badged with the server's icon) and names the
        // place; "Group" = Android's multi-person layout (the title is the place, every line carries its sender).
        val groupLayout = n.isGroup && (place == null || devLayout() == "group")
        val style = NotificationCompat.MessagingStyle(me).setGroupConversation(groupLayout)
        if (groupLayout) style.setConversationTitle(place ?: n.title)
        val badged: android.graphics.Bitmap? = if (place != null) {
            // verify-fixes #4: the server's icon is resolved FIRST. It used to be asked for after the sender's picture, and by then the
            // wake's whole 3 s picture budget could be spent (netBudget() floors at 1 ms), so the badge fell back to the initials tile.
            val badge = serverBadge(context, n.serverId!!, n.serverName ?: "")
            val base = (if (pictures && last.authorUserId != null) avatarBitmap(last.authorUserId!!, anyone = true) else null)
                ?: initialsBitmap(context, last.authorUserId ?: last.authorName, last.authorName)
            NotifArt.withBadge(base, badge)
        } else null
        // The newest sender in the one-to-one layout: Android draws THEIR icon, so it carries the badge.
        val newestSender = if (!groupLayout && badged != null) androidx.core.app.Person.Builder().setName(line(last.authorName)).setKey(last.authorUserId ?: last.authorName)
            .setIcon(androidx.core.graphics.drawable.IconCompat.createWithBitmap(badged)).build() else null
        for ((i, l) in lines.withIndex()) {
            val who = if (i == lines.lastIndex && newestSender != null) newestSender else person(l.authorUserId, l.authorName)
            val msg = NotificationCompat.MessagingStyle.Message(l.text, l.atMs, who)
            // The newest image attachment rides along as the message's picture when it is already here or comes fast.
            if (i == lines.lastIndex && (l.media == "image" || l.media == "gif") && l.messageId.isNotEmpty()) {
                runBlocking { withTimeoutOrNull(netBudget()) { runCatching { Core.engine.fetchMedia(l.messageId) }.getOrNull() } }
                    ?.let { NotifArt.pictureUri(context, l.messageId, it) }?.let { msg.setData("image/png", it) }
            }
            style.addMessage(msg)
        }
        extra?.let { style.addMessage(it) }
        b.setStyle(style).setContentTitle(if (serverTitle) n.serverName else if (groupLayout || place == null) n.title else last.authorName).setContentText(if (serverTitle) "${line(last.authorName)}: ${last.text}" else if (place != null && groupLayout) "${last.authorName}: ${last.text}" else last.text)
            .setVisibility(lockVisibility())
            // The lock screen (when it hides content) shows this instead.
            .setPublicVersion(NotificationCompat.Builder(context, CH_MESSAGES).setSmallIcon(R.drawable.ic_notification)
                .setColor(0xFF25E0C8.toInt()).setContentTitle("Cipherline").setContentText(ReactionBanner.hiddenBody(n.reactionOnly)).build())
        if (place != null) {
            b.setSubText(place)
            b.setGroup(GROUP_SERVER + n.serverId)
            badged?.let { b.setLargeIcon(it) }
        } else n.senderUserId?.takeIf { pictures }?.let { avatarBitmap(it) }?.let { b.setLargeIcon(it) }
        // An Android "conversation" (11+): the banner leads with the person's picture even when
        // collapsed, sits in the Conversations section, and can be made a priority conversation.
        // B6: with "Show chats in share suggestions" off no shortcut is published at all (the banner stays a plain message banner).
        if (chat.cipherline.nativeapp.share.ShareShortcuts.enabled()) runCatching {
            val who = if (n.isGroup && place == null) null else lines.lastOrNull()?.let { person(it.authorUserId, it.authorName) }
            val icon = when {
                badged != null -> androidx.core.graphics.drawable.IconCompat.createWithBitmap(badged)
                n.isGroup -> androidx.core.graphics.drawable.IconCompat.createWithBitmap(initialsBitmap(context, n.conversationId, n.title))
                else -> who?.icon ?: androidx.core.graphics.drawable.IconCompat.createWithBitmap(initialsBitmap(context, n.senderUserId ?: n.title, n.title))
            }
            val open = PendingActions.intent(context).setAction(Intent.ACTION_VIEW).putExtra(EXTRA_CONVERSATION, n.conversationId)
                .apply { lines.firstOrNull()?.messageId?.takeIf { it.isNotEmpty() }?.let { putExtra(EXTRA_MESSAGE, it) } }
            val shortcut = androidx.core.content.pm.ShortcutInfoCompat.Builder(context, n.conversationId)
                .setShortLabel(if (serverTitle) n.serverName ?: place!! else place ?: n.title)
                .setLongLived(true)
                // share-redo: the same id is a Direct Share target (share/ShareShortcuts.kt); keep its share category when a banner re-pushes it.
                .setCategories(chat.cipherline.nativeapp.share.ShareShortcuts.CATEGORIES)
                .setIcon(icon)
                .setIntent(open)
                .setLocusId(androidx.core.content.LocusIdCompat(n.conversationId))
                .apply { if (who != null && !groupLayout) setPerson(who) }
                .build()
            androidx.core.content.pm.ShortcutManagerCompat.pushDynamicShortcut(context, shortcut)
            b.setShortcutInfo(shortcut)
        }
        if (on("notif.quick_reply_enabled", true) && !n.conversationId.startsWith("test:")) {
            val input = androidx.core.app.RemoteInput.Builder(EXTRA_REPLY).setLabel(if (place != null) "Reply in $place" else "Reply…").build()
            b.addAction(NotificationCompat.Action.Builder(0, "Reply", replyIntent(context, n.conversationId))
                .addRemoteInput(input)
                .setAllowGeneratedReplies(false)
                .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_REPLY)
                .setShowsUserInterface(false)
                .setAuthenticationRequired(authRequired())
                .build())
        }
        addReadAndMute(context, b, n)
        // Kept so a reply can be added to this very notification without rebuilding from the core.
        lastShown[n.conversationId] = n
        return b.build()
    }

    /** Dev only: `notif.dev_layout` = `group` flips a server banner to Android's multi-person layout. */
    private fun devLayout(): String? = if (chat.cipherline.nativeapp.BuildConfig.IS_DEV) setting("notif.dev_layout") else null

    private val serverBadges = android.util.LruCache<String, android.graphics.Bitmap>(16)
    /**
     * The server's icon (cached on the device, or fetched), else its fallback tile (iOS `NotifAvatarPlan`: icon, else server initials).
     * Never delays the banner: the whole lookup, cache read included, is capped at [ICON_MAX_MS] (iOS `perFetchTimeout` = 2 s), and a
     * miss is not cached so the next banner tries again. The core reads its disk cache first, so a cached icon returns at once.
     */
    private fun serverBadge(context: Context, serverId: String, name: String): android.graphics.Bitmap {
        serverBadges.get(serverId)?.let { return it }
        val bytes = runBlocking { withTimeoutOrNull(iconBudget()) { runCatching { Core.engine.serverImage(serverId, false) }.getOrNull() } }
        val img = bytes?.let { NotifArt.decode(it, 256) }
        val tile = NotifArt.serverTile(context, serverId, name, img)
        if (chat.cipherline.nativeapp.BuildConfig.IS_DEV) ClLog.i("Push", "server badge ${serverId.take(8)}: ${if (img != null) "icon" else if (bytes == null) "initials (no icon bytes: none on this device's server row, not cached, or not fetched in time)" else "initials (undecodable)"}")
        // The fallback is not cached: the icon may arrive for the next banner.
        if (img != null) serverBadges.put(serverId, tile)
        return tile
    }
    private const val ICON_MAX_MS = 2_000L
    /** The icon gets what is left of the wake's picture budget, but at least a second and never more than [ICON_MAX_MS]. */
    private fun iconBudget(): Long = netBudget().coerceIn(1_000L, ICON_MAX_MS)

    private val lastShown = java.util.concurrent.ConcurrentHashMap<String, NotificationFfi>()
    /** Banners showing a reply that did not go out: not taken down by the read-sync until dismissed. */
    private val keepBanner = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()
    private val avatarBitmaps = android.util.LruCache<String, android.graphics.Bitmap>(64)

    /** Account switch / sign-out: the previous account's notification state, shortcuts and cached pictures. */
    fun clearAccount(context: Context) {
        lastShown.clear(); avatarBitmaps.evictAll()
        activeConversation = null
        openRequests.value = null
        NotificationManagerCompat.from(context).cancelAll()
        chat.cipherline.nativeapp.share.ShareShortcuts.clear(context)
    }

    /** The sender's picture, round, from the device cache (a short network wait on a miss). */
    private fun avatarBitmap(userId: String, anyone: Boolean = false, budgetMs: Long? = null): android.graphics.Bitmap? {
        avatarBitmaps.get(userId)?.let { return it }
        // Desktop shows only a friend's picture in a banner. A server banner is the exception (owner
        // 2026-11-16): the sender is a member of a server you are in, whose picture is already on screen in-app.
        if (!anyone && !runCatching { Core.engine.isFriendOrSelf(userId) }.getOrDefault(false)) return null
        val bytes = runBlocking {
            // The first-frame still of an animated picture (a small cached PNG), the picture itself otherwise: a banner never decodes a GIF / WebP loop.
            Core.engine.avatarStill(userId, false) ?: withTimeoutOrNull(budgetMs ?: netBudget()) { Core.engine.avatarStill(userId, true) }
        } ?: return null
        val src = ImageGuard.decode(bytes, 512) ?: return null
        val size = minOf(src.width, src.height, 256)
        val out = android.graphics.Bitmap.createBitmap(size, size, android.graphics.Bitmap.Config.ARGB_8888)
        val canvas = android.graphics.Canvas(out)
        val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG or android.graphics.Paint.FILTER_BITMAP_FLAG)
        canvas.drawCircle(size / 2f, size / 2f, size / 2f, paint)
        paint.xfermode = android.graphics.PorterDuffXfermode(android.graphics.PorterDuff.Mode.SRC_IN)
        val side = minOf(src.width, src.height)
        val crop = android.graphics.Rect((src.width - side) / 2, (src.height - side) / 2, (src.width + side) / 2, (src.height + side) / 2)
        canvas.drawBitmap(src, crop, android.graphics.Rect(0, 0, size, size), paint)
        avatarBitmaps.put(userId, out)
        return out
    }

    /** The app's avatar fallback (ClAvatar): initials, abyss, on the user's palette colour. */
    internal fun initialsBitmap(context: Context, id: String, name: String): android.graphics.Bitmap {
        val size = 192
        val out = android.graphics.Bitmap.createBitmap(size, size, android.graphics.Bitmap.Config.ARGB_8888)
        val canvas = android.graphics.Canvas(out)
        val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
        paint.color = chat.cipherline.nativeapp.design.avatarColor(id).let { android.graphics.Color.argb((it.alpha * 255).toInt(), (it.red * 255).toInt(), (it.green * 255).toInt(), (it.blue * 255).toInt()) }
        canvas.drawCircle(size / 2f, size / 2f, size / 2f, paint)
        paint.color = 0xFF0B0F1E.toInt()
        paint.textSize = size * 0.38f
        paint.textAlign = android.graphics.Paint.Align.CENTER
        paint.typeface = runCatching { androidx.core.content.res.ResourcesCompat.getFont(context, R.font.nunito_extrabold) }.getOrNull()
        val text = chat.cipherline.nativeapp.design.initialsFor(name)
        canvas.drawText(text, size / 2f, size / 2f - (paint.descent() + paint.ascent()) / 2, paint)
        return out
    }

    /**
     * The caller's round picture for the ringing notification (owner 2026-11-21: "the incoming call doesn't have the profile picture of
     * who is calling"): the same device-side fetch + decrypt as a message banner's avatar (static first frame of an animated one), the
     * initials tile when they have none / it is not on the device yet. Anyone may ring from a server, so no friend gate. Blocks:
     * call from a background thread. [networkMs] = how long a picture that is not cached may take (0 = cache only).
     */
    fun callerBitmap(context: Context, userId: String, name: String, networkMs: Long): android.graphics.Bitmap =
        runCatching { if (userId.isEmpty()) null else avatarBitmap(userId, anyone = true, budgetMs = networkMs.coerceAtLeast(1)) }.getOrNull()
            ?: initialsBitmap(context, userId, name)

    private fun avatarIcon(userId: String, anyone: Boolean = false) = avatarBitmap(userId, anyone)?.let { androidx.core.graphics.drawable.IconCompat.createWithBitmap(it) }

    /**
     * The wake gives ~10 s; pictures that are not on the device yet may use this much of it in total
     * for one banner (never blocking the banner on them: past the budget the initials tile stands in).
     */
    private const val NET_BUDGET_MS = 3_000L
    private val netStart = ThreadLocal<Long>()
    private fun beginNetBudget() { netStart.set(System.currentTimeMillis()) }
    private fun netBudget(): Long {
        val start = netStart.get() ?: return 2_500
        return (NET_BUDGET_MS - (System.currentTimeMillis() - start)).coerceAtLeast(1)
    }

    /**
     * Inline reply. The notification shows the reply at once (that is what makes it feel
     * instant), then the message is sent and the core waits for the server to take it before
     * Android may suspend the app again.
     */
    fun reply(context: Context, conversationId: String, text: String) {
        val nm = NotificationManagerCompat.from(context)
        val shown = lastShown[conversationId]
        val mine = NotificationCompat.MessagingStyle.Message(text, System.currentTimeMillis(), null as androidx.core.app.Person?)
        if (shown != null) runCatching { nm.notify(conversationId, ID_MESSAGE, build(context, shown, alert = false, extra = mine)) }
        val sent = runBlocking { withTimeoutOrNull(9_000) { runCatching { Core.engine.sendTextNow(conversationId, text) }.getOrDefault(false) } } ?: false
        runCatching { Core.engine.markRead(conversationId) }
        if (sent) {
            // Replied and read: the banner has done its job (desktop clears it too). A beat first, so the
            // sent text reads as confirmation and System UI's "sending" state is over before it goes.
            runCatching { Thread.sleep(1_200) }
            nm.cancel(conversationId, ID_MESSAGE)
            lastShown.remove(conversationId)
            refreshSummary(context)
        } else {
            // Still in the outbox: it goes with the next flush (opening the app, network back).
            val note = "Not sent yet — it goes when Cipherline is back online"
            val n = shown ?: NotificationFfi(conversationId, "Cipherline", note, 0u, false, null, emptyList(), false, 0u, null, null, null, false)
            val failed = NotificationCompat.MessagingStyle.Message("$text  ·  $note", System.currentTimeMillis(), null as androidx.core.app.Person?)
            keepBanner.add(conversationId)
            runCatching { nm.notify(conversationId, ID_MESSAGE, build(context, n, alert = false, extra = failed)) }
        }
    }

    private fun replyIntent(context: Context, conversationId: String): PendingIntent {
        // Security review A-04: the conversation rides in the intent DATA, not an extra. A mutable PendingIntent lets whoever fires it
        // (System UI, a notification listener) fill in extras, and a fill-in extra overwrites ours; `Intent.fillIn` never replaces data
        // that is already set (we don't pass FILL_IN_DATA), so the id cannot be redirected. The component is explicit and the package pinned.
        val intent = Intent(context, ReplyReceiver::class.java).setPackage(context.packageName).setData(android.net.Uri.parse(ReplyRoute.build(conversationId)))
        // MUTABLE only because RemoteInput must write the typed text (a result Bundle) into this intent; nothing else is read from it.
        return PendingIntent.getBroadcast(context, conversationId.hashCode() + 1, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE)
    }

    private const val ID_MESSAGE = 1
    private const val ID_CALL = 2

    private fun openIntent(context: Context, conversationId: String?, messageId: String? = null): PendingIntent {
        val intent = PendingActions.intent(context).apply {
            if (conversationId != null) putExtra(EXTRA_CONVERSATION, conversationId)
            // The first unread message the banner announces: the thread opens there, not at the bottom.
            if (conversationId != null && messageId != null) putExtra(EXTRA_MESSAGE, messageId)
        }
        return PendingIntent.getActivity(context, conversationId.hashCode(), intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    /** After Reply: "Mark as read", then "Mute" (a chat or channel's own level, as in-app; Android shows three actions). */
    private fun addReadAndMute(context: Context, b: NotificationCompat.Builder, n: NotificationFfi) {
        if (n.conversationId.startsWith("test:")) return
        val auth = authRequired()
        b.addAction(NotificationCompat.Action.Builder(0, "Mark as read", markReadIntent(context, n.conversationId)).setAuthenticationRequired(auth).build())
        b.addAction(NotificationCompat.Action.Builder(0, "Mute", muteIntent(context, n.conversationId)).setAuthenticationRequired(auth).build())
    }

    private fun muteIntent(context: Context, conversationId: String): PendingIntent {
        val intent = Intent(context, MuteReceiver::class.java).setAction(ACTION_MUTE).putExtra(EXTRA_CONVERSATION, conversationId)
        return PendingIntent.getBroadcast(context, conversationId.hashCode() + 2, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    /**
     * The banner's Mute: the same level the in-app menus set (a channel's own override / a DM or group's level = "none":
     * no banner for plain messages, a ping still rings). The banner button has no durations (desktop's banner has none either).
     * The banner goes; the messages stay unread; unmute in the channel menu / chat info.
     */
    fun mute(context: Context, id: String) {
        runCatching {
            Core.open(context.applicationContext)
            // A channel banner's Mute = "until I turn it back on" in the timed-mute record (the same one the menus show); a DM / group keeps its level.
            if (Core.engine.conversation(id) != null) Core.engine.setChatNotifMode(id, "none") else Core.engine.muteSet(id, "forever")
        }
        dismiss(context, id)
    }

    private fun markReadIntent(context: Context, conversationId: String): PendingIntent {
        val intent = Intent(context, MarkReadReceiver::class.java).setAction(ACTION_MARK_READ).putExtra(EXTRA_CONVERSATION, conversationId)
        return PendingIntent.getBroadcast(context, conversationId.hashCode(), intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    /** `{t: call}`: ring. Calls pierce do-not-disturb like a mention does (desktop). */
    /**
     * `{t: call}` (background thread): the core pulls the `call_key`, checks the call is live and
     * rings (IncomingCall) — the notifier draws it. `{t: call_end}` stops it.
     */
    fun showCall(context: Context, callId: String) {
        if (!on("notif.enabled", true) || !permitted(context)) return
        if (runCatching { Core.open(context.applicationContext) }.isFailure) return
        if (!Core.engine.isSignedIn()) return
        chat.cipherline.nativeapp.calls.CallManager.init(context)
        val call = runBlocking { withTimeoutOrNull(9_000) { Core.engine.handleCallPush(callId) } } ?: return
        chat.cipherline.nativeapp.calls.IncomingCallNotifier.show(context, call, blocking = true)
    }

    fun endCall(context: Context, callId: String) {
        runCatching { Core.open(context.applicationContext); Core.engine.handleCallEndPush(callId) }
        chat.cipherline.nativeapp.calls.IncomingCallNotifier.cancel(context)
    }

    /** Settings → Notifications → "Send a test notification": through the real gate and channel. */
    fun postTest(context: Context) {
        if (!permitted(context)) return
        ensureChannels(context)
        val n = NotificationFfi("test:notif", "Cipherline", "This is a test notification. If you can read this, notifications work.", 1u, false, null, emptyList(), false, 0u, null, null, null, false)
        val ctx = alertContext().copy(foreground = false)
        val d = runCatching { Core.engine.notifAlert("test:notif", false, ctx) }.getOrNull()
        val nm = NotificationManagerCompat.from(context)
        if (d != null && !d.show) {
            val why = when {
                d.reason.startsWith("dnd:") -> "Do Not Disturb is on (${d.reason.removePrefix("dnd:").replace('_', ' ')}), so a test would be held back too."
                d.reason == "master_off" -> "Notifications are switched off."
                else -> "Held back by your settings (${d.reason})."
            }
            runCatching { nm.notify("test:notif", ID_MESSAGE, NotificationCompat.Builder(context, CH_SYSTEM).setSmallIcon(R.drawable.ic_notification)
                .setColor(0xFF25E0C8.toInt()).setContentTitle("Test notification").setContentText(why).setAutoCancel(true).build()) }
            return
        }
        runCatching { nm.notify("test:notif", ID_MESSAGE, build(context, n, alert = d?.sound ?: true).also { }) }
        refreshSummary(context)
    }

    /**
     * `{t: wake}` (from a background thread): pull, decrypt, notify. Returns whether the pass COMPLETED (everything it needs was read).
     * `guarded`: a persisted WorkManager job is queued BEFORE the pass and cancelled when it completes (`WakeRetry`), so a process killed
     * mid-pass or a pass that could not finish (no network) is run again by the platform, not left for the next push.
     */
    fun handleWake(context: Context, guarded: Boolean = true): Boolean {
        // bg-battery: the ledger counts every pass (how many, how long, how many did not finish) so a report shows what the pushes cost.
        val t0 = System.currentTimeMillis()
        val complete = handleWakeInner(context, guarded)
        BgLedgerStore.note(context, "wake_pass", 1, System.currentTimeMillis() - t0)
        if (!complete) BgLedgerStore.note(context, "wake_incomplete")
        return complete
    }

    private fun handleWakeInner(context: Context, guarded: Boolean): Boolean {
        if (runCatching { Core.open(context.applicationContext) }.isFailure) return true
        if (!Core.engine.isSignedIn()) return true
        if (guarded) WakeRetry.arm(context)
        // FCM gives a high-priority message ~10 s of runtime; stay inside it.
        // wake-cost: a pass that runs out of time (big account, poor link) used to drop EVERYTHING it had already decrypted until the next
        // wake. The pass keeps running in the core's own runtime; what it has stored by now is notified now, the rest is retried.
        var timedOut = false
        val items = runBlocking { withTimeoutOrNull(9_000) { Core.engine.handleWake() } } ?: run { timedOut = true; runCatching { Core.engine.takeNotifications() }.getOrNull() }
        if (items != null) {
            post(context, items)
            postFriendRequests(context)
        }
        if (!timedOut) postMissedCalls(context)
        recheckReadState(context)
        // >>> near-phone-int: ONE call. agent/battery-3 rewrites this function: carry this line over in the merge. Inert with the sign-in flag off.
        chat.cipherline.nativeapp.near.RecoveryAlerts.onWake(context)
        // <<< near-phone-int
        val complete = !timedOut && runCatching { Core.engine.readStateFresh() }.getOrDefault(true)
        if (complete) WakeRetry.disarm(context)
        return complete
    }

    /**
     * late-notif: a `read_sync` push, "something you were told about was read on another of your devices". Reports reads this phone could
     * not, refreshes every read cursor, then withdraws the banners (and the group summary) of chats that are no longer unread. Posts nothing.
     * A lost or Doze-deferred push is repaired by the next wake / connect / open, which do the same sweep.
     */
    fun handleReadSync(context: Context) {
        if (runCatching { Core.open(context.applicationContext) }.isFailure) return
        if (!Core.engine.isSignedIn()) return
        runBlocking { withTimeoutOrNull(9_000) { runCatching { Core.engine.handleReadSync() } } }
        pruneRead(context)
    }

    /**
     * Calls nobody answered that this phone was not rung for (a computer of the owner was in use, so the server held the ring back, or the
     * app was not running): the server wakes the phone through the ordinary message wake once the message rule lets it, and the wake pass
     * ends here. Text is built on the phone (the core names the caller from the roster); same gates as a message (master switch, Do Not
     * Disturb, a muted chat is dropped in the core). A call whose ring already ended on this phone was shown by `CallManager`.
     */
    fun postMissedCalls(context: Context) {
        val missed = runBlocking { withTimeoutOrNull(5_000) { Core.engine.takeMissedCalls() } } ?: return
        if (missed.isEmpty() || !permitted(context)) return
        for (m in missed) {
            val d = runCatching { Core.engine.notifAlert(m.conversationId, false, alertContext()) }.getOrNull() ?: continue
            if (!d.show) continue
            chat.cipherline.nativeapp.calls.IncomingCallNotifier.missed(context, m.conversationId, m.callId, m.callerName)
        }
    }

    /**
     * The wake refreshes what other devices read BEFORE building banners. If that refresh failed or ran out of time
     * (flaky network on a Doze wake), the banners used the freshest state we had: look again now and take down any
     * that turn out to be read elsewhere.
     */
    private fun recheckReadState(context: Context) {
        if (!runCatching { Core.engine.readStateFresh() }.getOrDefault(true)) {
            runBlocking { withTimeoutOrNull(3_000) { runCatching { Core.engine.refreshReadState() } } }
        }
        pruneRead(context)
    }
}

/** FCM entry point. Data-only messages arrive here in the foreground AND the background. */
class PushService : FirebaseMessagingService() {
    private companion object { val KNOWN_PUSH_TYPES = setOf("wake", "read_sync", "call", "call_end", "security_alert", "approval") }

    override fun onNewToken(token: String) = Push.onNewToken(this, token)

    override fun onMessageReceived(message: RemoteMessage) {
        BgLedgerStore.note(this, "fcm:" + (message.data["t"]?.takeIf { it in KNOWN_PUSH_TYPES } ?: "other") + (if (Push.foreground) " (on screen)" else ""))
        Push.ensureChannels(this)
        when (message.data["t"]) {
            "wake" -> Push.handleWake(this)
            "read_sync" -> Push.handleReadSync(this)
            "call" -> message.data["call_id"]?.let { Push.showCall(this, it) }
            "call_end" -> message.data["call_id"]?.let { Push.endCall(this, it) }
            // Server v13: a recovery security alert is a VISIBLE generic push (+ the usual wake). Background: Android shows its block itself.
            // Foreground (here): the in-app alert. Inert with the proximity sign-in flag off (near/RecoveryAlerts.onSecurityPush).
            "security_alert" -> chat.cipherline.nativeapp.near.RecoveryAlerts.onSecurityPush(this)
            // `approval` carries a system notification block: Android shows it itself in the
            // background; in the foreground the app's own sign-in flow is already on screen.
            else -> {}
        }
    }
}

/** The notification's "Mark as read" action. */
class MarkReadReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(Push.EXTRA_CONVERSATION) ?: return
        val pending = goAsync()
        Push.dismiss(context, id)
        Thread {
            runCatching { Core.open(context.applicationContext); Core.engine.markRead(id) }
            pending.finish()
        }.start()
    }
}

/** The notification's "Mute". */
class MuteReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(Push.EXTRA_CONVERSATION) ?: return
        val pending = goAsync()
        Thread { runCatching { Push.mute(context, id) }; pending.finish() }.start()
    }
}

/** The notification's inline Reply. */
class ReplyReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        // The id comes from the data URI the notification was built with, never from an extra (A-04); anything malformed is dropped.
        val id = ReplyRoute.parse(intent.dataString) ?: return
        val text = androidx.core.app.RemoteInput.getResultsFromIntent(intent)?.getCharSequence(Push.EXTRA_REPLY)?.toString()?.trim()
        if (text.isNullOrEmpty()) return
        val pending = goAsync()
        Thread {
            runCatching { Core.open(context.applicationContext); Push.reply(context, id, text) }
            pending.finish()
        }.start()
    }
}

/** The inline Reply's destination, carried in the PendingIntent's data URI (security review A-04). Pure, so it can be tested off-device. */
object ReplyRoute {
    private const val PREFIX = "cipherline-reply://c/"
    private const val MAX_ID = 200

    fun build(conversationId: String): String = PREFIX + java.net.URLEncoder.encode(conversationId, "UTF-8")

    /** The conversation id, or null when [data] is not one of ours or the id is empty / absurd. */
    fun parse(data: String?): String? {
        if (data == null || !data.startsWith(PREFIX)) return null
        val raw = data.substring(PREFIX.length)
        if (raw.isEmpty() || raw.length > MAX_ID * 3) return null
        val id = runCatching { java.net.URLDecoder.decode(raw, "UTF-8") }.getOrNull() ?: return null
        return id.takeIf { it.isNotEmpty() && it.length <= MAX_ID }
    }
}
