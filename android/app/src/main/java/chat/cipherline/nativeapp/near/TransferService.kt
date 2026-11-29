package chat.cipherline.nativeapp.near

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
import androidx.core.app.ServiceCompat
import chat.cipherline.nativeapp.calls.FgsGate
import chat.cipherline.nativeapp.calls.TransferFgsPolicy
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.core.BgLedgerStore
import chat.cipherline.nativeapp.core.ServiceWatch
import chat.cipherline.nativeapp.core.StallWatch
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import uniffi.cl_ffi.NearStateFfi

/**
 * Background behaviour of the own-device history transfer (both directions): while bytes move, a `dataSync` foreground service keeps the
 * process, the CPU and the Wi-Fi radio up when the person switches apps or turns the screen off, with an ongoing, silent notification
 * ("Bringing your history over from <device> · 45 %"). The notification names the other device only, never any history content. The
 * service holds no transfer state: [Near.state] does; it starts when the person asks for the history or approves sending it (the app is on
 * screen then: they just tapped Transfer or Send, so Android allows the start) and stops itself as soon as the session ends ([keepsService]).
 */
class TransferService : Service() {
    private val gate get() = Companion.gate
    private var scope: CoroutineScope? = null
    private var cpu: PowerManager.WakeLock? = null
    private var wifi: WifiManager.WifiLock? = null
    private var dog: kotlinx.coroutines.Job? = null
    private var fgsMark = 0L

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // callservice-fgs: startForeground FIRST on every start (a service started with startForegroundService that stops or returns
        // without it kills the app). Channel / notification failures are contained; a refused dataSync type (e.g. Android 15's 6 h quota
        // spent) falls back to a no-prerequisite type instead of stopping un-foregrounded.
        val nm = getSystemService(NotificationManager::class.java)
        runCatching { nm.createNotificationChannel(NotificationChannel(CHANNEL, "History transfer", NotificationManager.IMPORTANCE_LOW)) }
        val note = runCatching { build(Near.state.value) }.getOrElse {
            NotificationCompat.Builder(this, CHANNEL).setSmallIcon(R.drawable.ic_notification).setOngoing(true).setContentText("Bringing your history over").build()
        }
        var ok = false
        for (t in TransferFgsPolicy.attempts(Build.VERSION.SDK_INT)) {
            try { ServiceCompat.startForeground(this, NOTIFICATION_ID, note, t); ok = true; break }
            catch (e: Exception) { chat.cipherline.nativeapp.core.ClLog.w("TransferService", "startForeground(type=$t) refused (${e.javaClass.simpleName})") }
        }
        val stopNow = gate.commandForegrounded()
        if (!ok) { lastRefusedMs = System.currentTimeMillis(); running = false; stopSelf(startId); return START_NOT_STICKY }
        // A stop (transfer ended) that arrived while this start was in flight: foreground is established, so stopping is now legal.
        if (stopNow || !keepsService(Near.state.value.role, Near.state.value.phase)) {
            runCatching { ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE) }; running = false; stopSelf(); return START_NOT_STICKY
        }
        if (cpu == null) cpu = getSystemService(PowerManager::class.java)?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "cipherline:history")?.apply { setReferenceCounted(false); acquire(ServiceWatch.TRANSFER_LOCK_MS) }
        if (wifi == null) wifi = (applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager)
            ?.createWifiLock(if (Build.VERSION.SDK_INT >= 29) WifiManager.WIFI_MODE_FULL_LOW_LATENCY else WifiManager.WIFI_MODE_FULL_HIGH_PERF, "cipherline:history")?.apply { setReferenceCounted(false); acquire() }
        if (scope == null) {
            val s = CoroutineScope(SupervisorJob() + Dispatchers.Main); scope = s
            s.launch { Near.state.collect { st -> if (!keepsService(st.role, st.phase)) stopSelf() else nm.notify(NOTIFICATION_ID, build(st)) } }
            // bg-battery: a transfer whose bytes stopped moving must not hold the foreground service, the CPU and a full-power Wi-Fi lock for hours.
            // The wake lock is a short lease renewed only while bytes move; the stall backstop ends the service well after the core's own 15-minute pause cap.
            dog = s.launch {
                val stall = StallWatch(ServiceWatch.TRANSFER_STALL_MS)
                fgsMark = System.currentTimeMillis()
                BgLedgerStore.note(applicationContext, "fgs:transfer")
                while (true) {
                    kotlinx.coroutines.delay(ServiceWatch.TICK_MS)
                    val now = System.currentTimeMillis()
                    BgLedgerStore.span(applicationContext, "fgs:transfer", fgsMark, now); fgsMark = now
                    val st = Near.state.value
                    val moved = !stall.stalled(st.transfer?.bytesDone?.toLong() ?: 0L, now)
                    if (moved) runCatching { cpu?.acquire(ServiceWatch.TRANSFER_LOCK_MS) }
                    else {
                        chat.cipherline.nativeapp.core.ClLog.w("TransferService", "no bytes moved for ${ServiceWatch.TRANSFER_STALL_MS / 60_000} min; stopping the service")
                        BgLedgerStore.note(applicationContext, "fgs:transfer stalled stopped")
                        lastRefusedMs = System.currentTimeMillis(); running = false
                        runCatching { ServiceCompat.stopForeground(this@TransferService, ServiceCompat.STOP_FOREGROUND_REMOVE) }
                        stopSelf(); return@launch
                    }
                }
            }
        }
        return START_NOT_STICKY
    }

    private fun build(s: NearStateFfi): Notification {
        val sender = s.role == "own_sender" || s.role == "approver"
        val device = peerName(s)
        val t = s.transfer
        val pct = t?.let { if (it.bytesTotal > 0uL) ((it.bytesDone.toLong() * 100) / it.bytesTotal.toLong()).toInt().coerceIn(0, 100) else 0 } ?: 0
        val open = PendingIntent.getActivity(this, 7, packageManager.getLaunchIntentForPackage(packageName), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val sub = transferNoteLine(s.phase, sender, s.paused != null, t?.reconnecting == true, t?.bytesDone?.toLong(), t?.bytesTotal?.toLong(), device)
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(S.f(if (sender) S.sndT else S.bnT, "device" to device))
            .setContentText(sub)
            .setProgress(100, pct, t == null || t.bytesDone == 0uL)
            .setOngoing(true).setOnlyAlertOnce(true).setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setContentIntent(open)
            .build()
    }

    /** Android 14+/15: dataSync's time budget is spent. Must stop within seconds; the transfer itself carries on in-process while the app is visible, and [follow] may bring the service back later. */
    override fun onTimeout(startId: Int) { endForTimeout(startId) }
    override fun onTimeout(startId: Int, fgsType: Int) { endForTimeout(startId) }
    private fun endForTimeout(startId: Int) {
        chat.cipherline.nativeapp.core.ClLog.w("TransferService", "dataSync time limit reached; stopping the service")
        lastRefusedMs = System.currentTimeMillis(); running = false
        runCatching { ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE) }
        stopSelf(startId)
    }

    override fun onDestroy() {
        gate.destroyed(); running = false
        if (fgsMark > 0) BgLedgerStore.span(applicationContext, "fgs:transfer", fgsMark, System.currentTimeMillis()); fgsMark = 0
        dog?.cancel(); scope?.cancel(); scope = null
        runCatching { cpu?.takeIf { it.isHeld }?.release() }; cpu = null
        runCatching { wifi?.takeIf { it.isHeld }?.release() }; wifi = null
        super.onDestroy()
    }

    companion object {
        private const val CHANNEL = "history_transfer"
        private const val NOTIFICATION_ID = 7302
        @Volatile private var running = false
        @Volatile private var lastRefusedMs = 0L
        internal val gate = FgsGate()
        /** Called on every Near state change: start once a transfer of this device's own history begins, the service stops itself after. */
        fun follow(ctx: Context, s: NearStateFfi) {
            val keep = keepsService(s.role, s.phase)
            if (TransferFgsPolicy.shouldStart(keep, running, System.currentTimeMillis(), lastRefusedMs)) {
                gate.requestStart()
                try {
                    androidx.core.content.ContextCompat.startForegroundService(ctx, Intent(ctx, TransferService::class.java))
                    running = true
                } catch (e: Exception) {
                    gate.startRefused(); lastRefusedMs = System.currentTimeMillis()
                    chat.cipherline.nativeapp.core.ClLog.w("TransferService", "start refused (${e.javaClass.simpleName})")
                }
            } else if (!keep) {
                running = false; lastRefusedMs = 0L
                // Never destroy the service between startForegroundService and its startForeground: a stop in that window is deferred.
                if (gate.requestStop() == FgsGate.Stop.NOW) runCatching { ctx.stopService(Intent(ctx, TransferService::class.java)) }
            }
        }
    }
}

/**
 * The phases in which the service keeps the process (and its socket, Wi-Fi and CPU) alive. Pure, for tests.
 *
 * Bytes moving or waiting to resume, as before; and (xfer-bg, owner 2026-11-27: "transferring history doesn't work at least on android … I have to go
 * out of my app to get the authenticator code") the whole SET-UP of an own-device transfer: the asking phone from the moment it asks, the holding phone
 * from the moment its person approved. The set-up runs over messages (answer, then the local-network proof: caps, lan_offer, the computer dialling
 * THIS phone's listener), and the computer waits only ~20 s per step. Without the service a phone the person had left (to read the authenticator code
 * the computer's gate asks for, on this very phone) was a cached process: Android froze it within seconds and the core had closed its socket after the
 * 60 s background grace, so the computer's answer and its dial went unanswered and the transfer failed while the person was typing the code.
 */
fun keepsService(role: String, phase: String): Boolean = when {
    role in setOf("own_receiver", "own_sender", "approver", "new_device") && (phase == "transferring" || phase == "transfer_paused") -> true
    role == "own_receiver" -> phase == "awaiting_approval" || phase in OWN_SETUP_PHASES
    role == "own_sender" -> phase in OWN_SETUP_PHASES   // its sheet ("awaiting_approval") is on screen: nothing to keep yet
    else -> false
}
/** Between the answer and the first byte (the local-network proof). */
val OWN_SETUP_PHASES = setOf("peer_connected", "negotiating", "proving_lan", "proof_verified", "approving", "approved")

/** The notification's second line. Pure, for tests. */
fun transferNoteLine(phase: String, sender: Boolean, paused: Boolean, reconnecting: Boolean, bytesDone: Long?, bytesTotal: Long?, device: String): String = when {
    paused -> "Paused"
    phase == "awaiting_approval" && !sender -> "Waiting for $device to confirm. You can switch apps."
    phase in OWN_SETUP_PHASES -> "Connecting to $device over your Wi-Fi"
    phase == "transfer_paused" || reconnecting -> "Waiting for the connection"
    bytesDone == null || bytesDone == 0L -> "Getting it ready"
    else -> "${fmtBytes(bytesDone)} of ${fmtBytes(bytesTotal ?: 0L)}"
}
