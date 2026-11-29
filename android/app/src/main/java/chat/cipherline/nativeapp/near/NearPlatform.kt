package chat.cipherline.nativeapp.near

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothManager
import android.bluetooth.le.AdvertiseCallback
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertiseSettings
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelUuid
import chat.cipherline.nativeapp.core.ClLog
import uniffi.cl_ffi.BleAdapterFfi
import uniffi.cl_ffi.NearPlatformFfi
import uniffi.cl_ffi.NetIfaceFfi
import java.net.NetworkInterface

/**
 * Everything the core asks of the phone (docs/handoff/near-sync.md "What the platforms implement").
 * Bluetooth: ONE non-connectable, nameless advertisement of the 128-bit UUID the core gives, and an unfiltered low-latency scan that hands every
 * 128-bit service UUID it sees back to the core; both are foreground-only and stop on every exit path (core stop, our own cap, app leaves the screen).
 */
class AndroidNearPlatform(private val app: Context) : NearPlatformFfi {
    private val main = Handler(Looper.getMainLooper())
    private val btManager get() = app.getSystemService(BluetoothManager::class.java)
    private val adapter: BluetoothAdapter? get() = btManager?.adapter
    private var advCb: AdvertiseCallback? = null
    private var scanCb: ScanCallback? = null
    private val stopAdv = Runnable { bleAdvertiseStop() }
    private val stopScan = Runnable { bleScanStop() }

    private fun has(p: String) = app.checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED
    fun hasAdapterImpl() = adapter != null
    fun hasBleRuntime() = Build.VERSION.SDK_INT < 31 || (has(Manifest.permission.BLUETOOTH_ADVERTISE) && has(Manifest.permission.BLUETOOTH_SCAN))

    override fun bleAdapter(): BleAdapterFfi {
        val a = adapter
        val sdk31 = Build.VERSION.SDK_INT >= 31
        val d = decideAdapter(
            Build.VERSION.SDK_INT, a != null,
            sdk31 && has(Manifest.permission.BLUETOOTH_ADVERTISE), sdk31 && has(Manifest.permission.BLUETOOTH_SCAN),
            Near.btPromptPending, a?.isEnabled == true, a?.bluetoothLeAdvertiser != null,
        )
        return when (d) {
            Adapter.Unknown -> BleAdapterFfi.UNKNOWN; Adapter.Usable -> BleAdapterFfi.USABLE; Adapter.Off -> BleAdapterFfi.OFF; Adapter.Unsupported -> BleAdapterFfi.UNSUPPORTED
            // Refused: may the app ask again, or only Settings can change it ("don't ask again" / refused twice)?
            Adapter.Denied -> if (permanentlyDenied(false, NearNeeds.askedBefore(app), rationale())) BleAdapterFfi.DENIED_PERMANENTLY else BleAdapterFfi.DENIED
        }
    }

    // The core polls ble_adapter() every 50 ms while it waits for a fix: the rationale query is cached for a second.
    @Volatile private var rationaleAt = 0L
    @Volatile private var rationaleVal = true
    private fun rationale(): Boolean {
        val now = android.os.SystemClock.elapsedRealtime()
        if (now - rationaleAt < 1_000) return rationaleVal
        val a = Near.activity() ?: return rationaleVal   // no activity: keep the last answer (never claim "permanent" blind)
        rationaleVal = a.shouldShowRequestPermissionRationale(Manifest.permission.BLUETOOTH_SCAN) || a.shouldShowRequestPermissionRationale(Manifest.permission.BLUETOOTH_ADVERTISE)
        rationaleAt = now
        return rationaleVal
    }

    @SuppressLint("MissingPermission")
    override fun bleAdvertiseStart(uuid: String) {
        main.post {
            val u = parseCoreUuid(uuid) ?: return@post
            val adv = adapter?.bluetoothLeAdvertiser
            if (adv == null || !hasBleRuntime() || Build.VERSION.SDK_INT < 31) return@post
            bleAdvertiseStopNow()
            val settings = AdvertiseSettings.Builder().setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_LATENCY).setTxPowerLevel(AdvertiseSettings.ADVERTISE_TX_POWER_MEDIUM)
                .setConnectable(false).setTimeout(20_000).build()
            val data = AdvertiseData.Builder().setIncludeDeviceName(false).setIncludeTxPowerLevel(false).addServiceUuid(ParcelUuid(u)).build()
            val cb = object : AdvertiseCallback() { override fun onStartFailure(errorCode: Int) { ClLog.i("CLNEAR", "advertise failed $errorCode") } }
            advCb = cb
            runCatching { adv.startAdvertising(settings, data, cb) }.onFailure { ClLog.i("CLNEAR", "advertise threw ${it.javaClass.simpleName}") }
            main.removeCallbacks(stopAdv); main.postDelayed(stopAdv, 24_000)   // core cap is 20 s; ours is a backstop
        }
    }

    @SuppressLint("MissingPermission")
    private fun bleAdvertiseStopNow() {
        main.removeCallbacks(stopAdv)
        val cb = advCb ?: return
        advCb = null
        runCatching { if (hasBleRuntime()) adapter?.bluetoothLeAdvertiser?.stopAdvertising(cb) }
    }
    override fun bleAdvertiseStop() { main.post { bleAdvertiseStopNow() } }

    @SuppressLint("MissingPermission")
    override fun bleScanStart() {
        main.post {
            val sc = adapter?.bluetoothLeScanner
            if (sc == null || !hasBleRuntime() || Build.VERSION.SDK_INT < 31) return@post
            bleScanStopNow()
            val seen = HashSet<String>()
            val cb = object : ScanCallback() {
                override fun onScanResult(callbackType: Int, result: ScanResult) {
                    val uuids = result.scanRecord?.serviceUuids ?: return
                    for (p in uuids) {
                        val u = p.uuid
                        if (isBaseExpanded(u)) continue   // 16/32-bit: not a 128-bit service UUID
                        val t = coreUuidText(u)
                        if (seen.add(t) || seen.size > 4096) runCatching { Near.engine()?.nearBleSeen(t) }
                    }
                }
                override fun onScanFailed(errorCode: Int) { ClLog.i("CLNEAR", "scan failed $errorCode") }
            }
            scanCb = cb
            // No filter: the UUID we want is encrypted per advertisement, so the scanner cannot know it in advance.
            runCatching { sc.startScan(null, ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build(), cb) }.onFailure { ClLog.i("CLNEAR", "scan threw ${it.javaClass.simpleName}") }
            main.removeCallbacks(stopScan); main.postDelayed(stopScan, 14_000)   // core cap is 12 s
        }
    }

    @SuppressLint("MissingPermission")
    private fun bleScanStopNow() {
        main.removeCallbacks(stopScan)
        val cb = scanCb ?: return
        scanCb = null
        runCatching { if (hasBleRuntime()) adapter?.bluetoothLeScanner?.stopScan(cb) }
    }
    override fun bleScanStop() { main.post { bleScanStopNow() } }

    /** Every exit path: the app leaves the screen, the session ends. */
    fun stopAllBle() { main.post { bleAdvertiseStopNow(); bleScanStopNow() } }

    /** On-link addresses of the active Wi-Fi or Ethernet network only: never cellular, never a VPN, never loopback. */
    override fun interfaces(): List<NetIfaceFfi> = runCatching {
        val cm = app.getSystemService(ConnectivityManager::class.java) ?: return emptyList()
        val out = ArrayList<NetIfaceFfi>()
        for (n in cm.allNetworks) {
            val caps = cm.getNetworkCapabilities(n) ?: continue
            val onLink = caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
            if (!onLink || caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) || caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) continue
            val lp = cm.getLinkProperties(n) ?: continue
            val name = lp.interfaceName ?: continue
            val index = runCatching { NetworkInterface.getByName(name)?.index }.getOrNull() ?: 0
            for (la in lp.linkAddresses) {
                val a = la.address
                if (a.isLoopbackAddress || a.isAnyLocalAddress) continue
                out += NetIfaceFfi(index.toUInt(), name, a.hostAddress?.substringBefore('%') ?: continue, la.prefixLength.toUByte())
            }
        }
        out
    }.getOrDefault(emptyList())

    override fun requestBiometric(requestId: String, reason: String) { ApproveGate.request(requestId) }
}

fun AndroidNearPlatform.hasAdapter(): Boolean = hasAdapterImpl()
