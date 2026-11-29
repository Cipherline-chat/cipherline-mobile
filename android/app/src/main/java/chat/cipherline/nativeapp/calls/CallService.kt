package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.core.BgLedgerStore
import chat.cipherline.nativeapp.core.IdleWatch
import chat.cipherline.nativeapp.core.ServiceWatch
import kotlinx.coroutines.delay
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.app.Person
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import chat.cipherline.nativeapp.MainActivity
import chat.cipherline.nativeapp.R
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch

/**
 * Keeps the process (mic, and camera while it is on) alive while a call is up and the app is in
 * the background, and owns the ongoing-call notification Android requires for it (N3): the call's
 * name, a running chronometer from the moment the room connected, and Mute / Hang up actions that
 * work from the shade and the lock screen. It holds no call state — [CallManager] does; it only
 * observes it. The notification names the call but never shows message content.
 *
 * While the call is up it also holds a partial wake lock and a Wi-Fi lock so the CPU and the radio
 * keep delivering audio with the screen off (background / screen-off behaviour).
 */
class CallService : Service() {
    private var scope: CoroutineScope? = null
    private var obs: Job? = null
    private var dog: Job? = null
    private var fgsMark = 0L
    private var title = "Cipherline"
    private var camera = false
    private val gate get() = Companion.gate
    private var cpu: PowerManager.WakeLock? = null
    private var wifi: WifiManager.WifiLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // callservice-fgs: startForeground FIRST, synchronously, on EVERY start, before anything that can throw or return. A
        // service that was started with startForegroundService and then stops / returns without it kills the whole app.
        title = intent?.getStringExtra(EXTRA_TITLE) ?: title
        camera = intent?.getBooleanExtra(EXTRA_CAMERA, false) == true
        val nm = getSystemService(NotificationManager::class.java)
        runCatching { nm.createNotificationChannel(NotificationChannel(CH_ONGOING, "Ongoing call", NotificationManager.IMPORTANCE_LOW)) }
        val note = runCatching { build(mic = true, since = null) }.getOrElse { minimalNotification() }
        val sdk = Build.VERSION.SDK_INT
        val micOk = checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) == android.content.pm.PackageManager.PERMISSION_GRANTED
        val camOk = checkSelfPermission(android.Manifest.permission.CAMERA) == android.content.pm.PackageManager.PERMISSION_GRANTED
        val attempts = CallFgsPolicy.attempts(sdk, camera, micOk, camOk)
        var foregrounded = false
        for (t in attempts) {
            try {
                ServiceCompat.startForeground(this, NOTIFICATION_ID, note, t)
                foregrounded = true
                // Degraded (no microphone type yet, e.g. the app is not visible): the next visible start upgrades it.
                pendingRetry = CallFgsPolicy.isDegraded(sdk, t)
                break
            } catch (e: Exception) { // SecurityException, ForegroundServiceStartNotAllowedException, MissingForegroundServiceTypeException...
                chat.cipherline.nativeapp.core.ClLog.w("CallService", "startForeground(type=$t) refused (${e.javaClass.simpleName})")
            }
        }
        val stopNow = gate.commandForegrounded()
        if (!foregrounded) {
            // Nothing is allowed right now (cannot happen for a start Android accepted, but never crash on it).
            pendingRetry = true
            stopSelf(startId); return START_NOT_STICKY
        }
        if (stopNow) { // a stop arrived while this start was in flight: we are foreground now, so stopping is legal
            runCatching { ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE) }
            stopSelf(); return START_NOT_STICKY
        }
        holdLocks()
        if (scope == null) {
            val s = CoroutineScope(SupervisorJob() + Dispatchers.Main)
            scope = s
            // bg-battery: a call service with no call behind it is an orphan (a teardown path that missed `CallService.stop`): it stops itself, and
            // its time is booked to the ledger while it lives.
            dog = s.launch {
                val idle = IdleWatch(ServiceWatch.CALL_ORPHAN_GRACE_MS)
                fgsMark = System.currentTimeMillis()
                BgLedgerStore.note(applicationContext, "fgs:call")
                while (true) {
                    delay(ServiceWatch.TICK_MS)
                    val now = System.currentTimeMillis()
                    BgLedgerStore.span(applicationContext, "fgs:call", fgsMark, now); fgsMark = now
                    val st = CallManager.state.value
                    val busy = st is CallManager.State.InCall || st is CallManager.State.Securing
                    if (idle.shouldStop(busy, now)) {
                        chat.cipherline.nativeapp.core.ClLog.w("CallService", "no call behind the service for ${ServiceWatch.CALL_ORPHAN_GRACE_MS / 1000} s; stopping it")
                        BgLedgerStore.note(applicationContext, "fgs:call orphan stopped")
                        runCatching { ServiceCompat.stopForeground(this@CallService, ServiceCompat.STOP_FOREGROUND_REMOVE) }
                        stopSelf(); return@launch
                    }
                }
            }
            // Rebuild the notification when the mic flips or the room connects (chronometer base).
            obs = s.launch {
                val room = CallManager.state.flatMapLatest { (it as? CallManager.State.InCall)?.room?.let { r -> combine(r.micOn, r.connectedAtMs) { m, t -> m to t } } ?: flowOf(null) }
                room.collect { p -> if (p != null) nm.notify(NOTIFICATION_ID, build(mic = p.first, since = p.second)) }
            }
        }
        return START_NOT_STICKY
    }

    private fun minimalNotification(): Notification =
        NotificationCompat.Builder(this, CH_ONGOING).setSmallIcon(R.drawable.ic_notification).setOngoing(true).setContentText("Call in progress").build()

    /** Android 14+: a short-service floor type times out after ~3 min; promote to the full types if possible, else stop quietly. */
    override fun onTimeout(startId: Int) { promoteOrStop(startId) }
    override fun onTimeout(startId: Int, fgsType: Int) { promoteOrStop(startId) }

    private fun promoteOrStop(startId: Int) {
        val sdk = Build.VERSION.SDK_INT
        val micOk = checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) == android.content.pm.PackageManager.PERMISSION_GRANTED
        val camOk = checkSelfPermission(android.Manifest.permission.CAMERA) == android.content.pm.PackageManager.PERMISSION_GRANTED
        val rich = CallFgsPolicy.attempts(sdk, camera, micOk, camOk).firstOrNull { !CallFgsPolicy.isDegraded(sdk, it) }
        val ok = rich != null && runCatching { ServiceCompat.startForeground(this, NOTIFICATION_ID, build(mic = true, since = null), rich) }.isSuccess
        if (!ok) { runCatching { ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE) }; stopSelf(startId) }
    }

    private fun build(mic: Boolean, since: Long?): Notification {
        val open = PendingIntent.getActivity(
            this, 0, chat.cipherline.nativeapp.core.PendingActions.intent(this) { putExtra(EXTRA_SHOW_CALL, true) },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        fun act(code: Int, extra: String) = PendingIntent.getBroadcast(
            this, code, Intent(this, CallActionReceiver::class.java).putExtra(extra, true), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val b = NotificationCompat.Builder(this, CH_ONGOING)
            .setSmallIcon(R.drawable.ic_notification)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(open)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
        if (since != null) b.setUsesChronometer(true).setWhen(since).setShowWhen(true)
        // CallStyle ongoing: the call name, "Hang up", and the chronometer, as the system draws a phone call.
        b.setStyle(NotificationCompat.CallStyle.forOngoingCall(Person.Builder().setName(if (chat.cipherline.nativeapp.core.Push.callNameShown(this)) title else "Cipherline").setImportant(true).build(), act(31, EXTRA_LEAVE)))
        // L-6: honours the lock-screen setting; the lock-screen version never carries the call's name unless the person chose "show".
        b.setVisibility(chat.cipherline.nativeapp.core.Push.callVisibility())
        b.setPublicVersion(chat.cipherline.nativeapp.core.Push.callPublicVersion(this, CH_ONGOING, "Call in progress"))
        b.setContentText(if (mic) "Call in progress" else "Call in progress · muted")
        // A-05: Unmute (mic ON) needs the phone unlocked when the Screen Lock is on (Android 12+; the receiver enforces it on older versions).
        b.addAction(NotificationCompat.Action.Builder(0, if (mic) "Mute" else "Unmute", act(30, EXTRA_TOGGLE_MUTE))
            .setAuthenticationRequired(!mic && chat.cipherline.nativeapp.core.Push.authRequired()).build())
        return b.build()
    }

    @Suppress("WakelockTimeout")
    private fun holdLocks() {
        if (cpu == null) {
            cpu = getSystemService(PowerManager::class.java)?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "cipherline:call")?.apply { setReferenceCounted(false); acquire(4 * 60 * 60 * 1000L) }
        }
        if (wifi == null) {
            wifi = (applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager)
                ?.createWifiLock(if (Build.VERSION.SDK_INT >= 29) WifiManager.WIFI_MODE_FULL_LOW_LATENCY else WifiManager.WIFI_MODE_FULL_HIGH_PERF, "cipherline:call")
                ?.apply { setReferenceCounted(false); acquire() }
        }
    }

    override fun onDestroy() {
        gate.destroyed()
        if (fgsMark > 0) BgLedgerStore.span(applicationContext, "fgs:call", fgsMark, System.currentTimeMillis()); fgsMark = 0
        dog?.cancel(); obs?.cancel(); scope?.cancel(); scope = null
        runCatching { cpu?.takeIf { it.isHeld }?.release() }; cpu = null
        runCatching { wifi?.takeIf { it.isHeld }?.release() }; wifi = null
        super.onDestroy()
    }

    companion object {
        private const val CH_ONGOING = "call_ongoing"
        private const val NOTIFICATION_ID = 0xCA11
        private const val EXTRA_TITLE = "title"
        private const val EXTRA_CAMERA = "camera"
        const val EXTRA_SHOW_CALL = "show_call"
        const val EXTRA_TOGGLE_MUTE = "toggle_mute_call"
        const val EXTRA_LEAVE = "leave_call"

        /** The last start was refused (app not visible): [retryIfPending] starts it again from MainActivity.onStart. */
        @Volatile var pendingRetry = false
        private var lastTitle = "Cipherline"
        private var lastCamera = false
        fun retryIfPending(context: Context) {
            if (!pendingRetry || CallManager.state.value !is CallManager.State.InCall) return
            pendingRetry = false
            runCatching { start(context, lastTitle, lastCamera) }
        }

        /** Orders start vs stop so a stop can never destroy the service before its startForeground ran. */
        internal val gate = FgsGate()

        fun start(context: Context, title: String, camera: Boolean) {
            lastTitle = title; lastCamera = camera
            // Android 12+ refuses a foreground-service start from the background (ForegroundServiceStartNotAllowedException): never
            // let that end the call or the process — start it when the app is visible again.
            gate.requestStart()
            try {
                ContextCompat.startForegroundService(
                    context,
                    Intent(context, CallService::class.java).putExtra(EXTRA_TITLE, title).putExtra(EXTRA_CAMERA, camera),
                )
            } catch (e: Exception) {
                gate.startRefused()
                chat.cipherline.nativeapp.core.ClLog.w("CallService", "start refused (${e.javaClass.simpleName}); retrying when the app is visible")
                pendingRetry = true
            }
        }

        fun stop(context: Context) {
            when (gate.requestStop()) {
                FgsGate.Stop.NOW -> runCatching { context.stopService(Intent(context, CallService::class.java)) }
                FgsGate.Stop.DEFERRED -> Unit // onStartCommand stops itself right after startForeground
                FgsGate.Stop.NOTHING -> Unit
            }
            pendingRetry = false
        }
    }
}
