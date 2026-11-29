package chat.cipherline.nativeapp.near

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.SdTile
import kotlinx.coroutines.flow.MutableStateFlow

/**
 * The permission pop-up (owner 2026-11-20): Bluetooth ("Nearby devices") is declared only with the sign-in on and asked for only when a check needs
 * it; when it is refused, switched off, or local-network access is off, a sheet explains that it is needed to prove the two devices are next to each
 * other, with the one button that fixes it. The core's `NearStateFfi.needs` (while a check waits, up to 20 s) and `near_readiness()` (before a
 * session) are the only source; the same session resumes once the fix lands (the core polls `ble_adapter()`; `near_permissions_changed()` on return).
 */
object NearNeeds {
    /** `near_readiness()` codes shown before a session starts (only fixable ones the person has met before; the first ask is the pre-prompt). */
    val upfront = MutableStateFlow<List<String>>(emptyList())
    /** Codes the person answered "Not now" / "OK" to in this session (not shown again until the session changes). */
    val answered = MutableStateFlow<Set<String>>(emptySet())
    /** "Use Wi‑Fi instead" chosen: the next Bluetooth wait of this session is skipped at once. */
    @Volatile var wifiChosen = false
    /** The phone left for Settings / the system dialog: tell the core on return. */
    @Volatile var awayForFix = false
    /** "Not now" on the first-use pre-prompt means "go on with Wi‑Fi": carried into the session it starts. */
    @Volatile var pendingWifi = false

    private fun prefs(ctx: Context) = ctx.applicationContext.getSharedPreferences("near_perm", Context.MODE_PRIVATE)
    fun askedBefore(ctx: Context) = prefs(ctx).getBoolean("bt_asked", false)
    fun markAsked(ctx: Context) { prefs(ctx).edit().putBoolean("bt_asked", true).apply() }

    /** A new session (a new code / a new scan): forget the per-session answers and read readiness. */
    fun onSessionStart(ctx: Context) {
        answered.value = emptySet(); wifiChosen = pendingWifi; pendingWifi = false
        val e = Near.engine() ?: return
        val codes = runCatching { e.nearReadiness() }.getOrDefault(emptyList()).map { it.code }
        upfront.value = codes.filter { it != "bluetooth_denied" || askedBefore(ctx) }
    }

    /** MainActivity.onResume: back from Settings or the system dialog. */
    fun onResume() {
        // back from a system dialog: it is no longer up, whatever happened to its result callback
        if (Near.prePrompt.value == null) Near.btPromptPending = false
        runCatching { Near.engine()?.nearPermissionsChanged() }
        if (awayForFix) { awayForFix = false; upfront.value = emptyList() }
    }
}

/** Is a check running (so "Use Wi‑Fi instead" can act on THIS session)? */
private fun liveCheck(phase: String) = phase in setOf("proving_ble", "proving_lan", "peer_connected", "negotiating", "showing_code", "scanning", "creating_session")

@Composable
fun NearNeedsHost() {
    val s by Near.state.collectAsState()
    val pp by Near.prePrompt.collectAsState()
    val upfront by NearNeeds.upfront.collectAsState()
    val answered by NearNeeds.answered.collectAsState()
    val ctx = LocalContext.current
    val launchers = rememberNeedLaunchers()
    val live = liveCheck(s.phase)
    val sessionCodes = s.needs.map { it.code }
    // "Use Wi‑Fi instead" was chosen earlier in this session: skip the Bluetooth wait the moment it starts.
    LaunchedEffect(sessionCodes, live) { if (live && NearNeeds.wifiChosen && sessionCodes.any { it.startsWith("bluetooth") }) runCatching { Near.engine()?.nearSkipBluetooth() } }
    val codes = (if (sessionCodes.isNotEmpty()) sessionCodes else if (live || s.phase == "idle") upfront else emptyList()).filter { it !in answered }
    val d = needDialog(codes, sessionLive = live && sessionCodes.isNotEmpty()) ?: return
    if (pp != null || Near.btPromptPending) return
    NeedSheet(d, onAnswered = { NearNeeds.answered.value = NearNeeds.answered.value + d.code }, ctx = ctx, l = launchers)
}

/** The system dialogs the pop-up starts. Registered by the HOST (always composed): a launcher inside the closing sheet would lose its result. */
class NeedLaunchers(val ask: (Array<String>) -> Unit, val enable: () -> Unit, val needConnect: () -> Unit)

@Composable
private fun rememberNeedLaunchers(): NeedLaunchers {
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        Near.btPromptPending = false
        NearNeeds.upfront.value = NearNeeds.upfront.value - setOf("bluetooth_denied", "bluetooth_denied_permanently")
        runCatching { Near.engine()?.nearPermissionsChanged() }
    }
    val enable = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { runCatching { Near.engine()?.nearPermissionsChanged() }; NearNeeds.upfront.value = NearNeeds.upfront.value - "bluetooth_off" }
    val ctx = LocalContext.current
    // Without "Nearby devices" the app may not ask to switch Bluetooth on: then the system's Bluetooth page does it.
    val needConnect = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok ->
        if (ok) runCatching { enable.launch(Intent(android.bluetooth.BluetoothAdapter.ACTION_REQUEST_ENABLE)) }
        else { NearNeeds.awayForFix = true; runCatching { ctx.startActivity(Intent(android.provider.Settings.ACTION_BLUETOOTH_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) } }
    }
    return remember { NeedLaunchers({ ask.launch(it) }, { runCatching { enable.launch(Intent(android.bluetooth.BluetoothAdapter.ACTION_REQUEST_ENABLE)) } }, { needConnect.launch(Manifest.permission.BLUETOOTH_CONNECT) }) }
}

@Composable
fun NeedSheet(d: NeedDialog, onAnswered: () -> Unit, ctx: Context, l: NeedLaunchers) {
    val bt = d.code.startsWith("bluetooth")
    ClSheet(onDismiss = onAnswered) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            SdTile(if (bt) NearIcons.Bluetooth else NearIcons.Wifi)
            ClText(d.title, Cl.Roles.modalTitle, align = TextAlign.Center)
            ClRich(d.body, Cl.Roles.body, align = TextAlign.Center)
            d.buttons.forEachIndexed { i, b ->
                val variant = if (i == 0) ClButtonVariant.Primary else if (b == NeedButton.NotNow) ClButtonVariant.Link else ClButtonVariant.Ghost
                ClButton(needButtonText(b), {
                    when (b) {
                        NeedButton.Allow -> closer.close {
                            if (bt && Build.VERSION.SDK_INT >= 31) {
                                Near.btPromptPending = true; NearNeeds.markAsked(ctx)
                                l.ask(arrayOf(Manifest.permission.BLUETOOTH_ADVERTISE, Manifest.permission.BLUETOOTH_SCAN))
                            } else if (!bt && Build.VERSION.SDK_INT >= 37) {
                                l.ask(arrayOf("android.permission.ACCESS_LOCAL_NETWORK"))
                            }
                        }
                        NeedButton.OpenSettings -> closer.close {
                            NearNeeds.awayForFix = true
                            runCatching { ctx.startActivity(Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.fromParts("package", ctx.packageName, null)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
                        }
                        NeedButton.TurnOn -> closer.close {
                            if (Build.VERSION.SDK_INT >= 31 && ctx.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) != PackageManager.PERMISSION_GRANTED) l.needConnect()
                            else l.enable()
                        }
                        NeedButton.UseWifi -> closer.close { NearNeeds.wifiChosen = true; onAnswered(); runCatching { Near.engine()?.nearSkipBluetooth() } }
                        NeedButton.NotNow, NeedButton.Ok -> closer.close { onAnswered() }
                    }
                }, variant = variant, fullWidth = true)
            }
        }
    }
}
