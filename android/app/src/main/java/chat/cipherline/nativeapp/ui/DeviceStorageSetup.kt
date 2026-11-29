package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClSelect
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdOption
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.SetupChoiceFfi

/**
 * Desktop `DeviceStorageSetupModal`: first-run "Set up storage on this device". Retention is per
 * device and never travels in a backup or sync, so a device the account has never used has no
 * choice yet and must ask once — after a password sign-in on a new phone, after a restore, after a
 * history transfer. It is keyed off state (core `device_setup.rs`), not a sign-in path, and cannot
 * be dismissed: until it is answered nothing has been decided about what this phone keeps.
 * An existing install that already chose a window is adopted silently (no nag).
 */
/** True while the first-run storage question is up, so other first-run sheets can wait their turn. */
object DeviceSetupGate {
    val pending = kotlinx.coroutines.flow.MutableStateFlow(true)   // true until the check says otherwise: nothing may jump the queue

    /** The check ran (onboarding resolved and not up): the question is up exactly when this device must answer it. */
    fun checked(needed: Boolean) { pending.value = needed }

    /** The question was answered (Save / Use recommended). signin-transfer: this used to leave [pending] TRUE for the rest of the
     *  session (the effect that lowered it on `needed = false` went with the retention-double-prompt fix), so on an existing account's
     *  fresh sign-in every sheet queued behind the storage question — "Bring your history over?", the backup offer, the passkey
     *  prompt — never came up. */
    fun answered() { pending.value = false }

    /** Sign-out / account switch: the next session checks again before anything may jump the queue. */
    fun reset() { pending.value = true }
}

/** What may come up after the storage question (MainActivity). Pure, unit-tested (`FirstRunOffersTest`): one sheet at a time, the
 *  history offer before the backup offer, neither over the storage question, a lock screen or a recovery wait. */
object FirstRunOffers {
    enum class Sheet { None, History, Backup }

    fun sheet(signedIn: Boolean, lockUp: Boolean, storagePending: Boolean, nearWaiting: Boolean, historyOffer: Boolean, backupOffer: Boolean): Sheet {
        if (!signedIn || lockUp || storagePending || nearWaiting) return Sheet.None
        if (historyOffer) return Sheet.History
        if (backupOffer) return Sheet.Backup
        return Sheet.None
    }
}

@Composable
fun DeviceStorageSetupHost() {
    var needed by remember { mutableStateOf(false) }
    // Decide before first render: not until the first-run onboarding has resolved and is not up (its Storage
    // step asks this same question). Core `standalone_prompt_may_ask`; DeviceSetupGate.pending stays true meanwhile.
    val onbResolved by chat.cipherline.nativeapp.ui.onboarding.OnboardingGate.resolved.collectAsState()
    val onbActive by chat.cipherline.nativeapp.ui.onboarding.OnboardingGate.active.collectAsState()
    val mayAsk = uniffi.cl_ffi.standaloneStoragePromptMayAsk(onbResolved, onbActive)
    LaunchedEffect(mayAsk) {
        if (!mayAsk) { needed = false; return@LaunchedEffect }
        needed = withContext(Dispatchers.IO) { runCatching { Core.engine.deviceSetupNeeded() }.getOrDefault(false) }
        DeviceSetupGate.checked(needed)
    }
    if (!mayAsk) return
    if (!needed) return
    val scope = rememberCoroutineScope()
    val recommended = remember { uniffi.cl_ffi.recommendedDeviceSetup() }
    val msgOpts = remember { uniffi.cl_ffi.retentionChoices(false).map { SdOption(it, uniffi.cl_ffi.retentionLabel(it)) } }
    val attOpts = remember { uniffi.cl_ffi.retentionChoices(true).map { SdOption(it, uniffi.cl_ffi.retentionLabel(it)) } }
    val chosen = remember { mutableStateMapOf<String, Pair<String, String>>().also { m -> recommended.forEach { m[it.chatType] = it.messages to it.attachments } } }
    var saving by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val labels = mapOf("dm" to "Direct messages", "group" to "Group chats", "server" to "Servers")

    fun submit(how: String) {
        if (saving != null) return
        saving = how; error = null
        val choices = if (how == "recommended") recommended else recommended.map { SetupChoiceFfi(it.chatType, chosen[it.chatType]!!.first, chosen[it.chatType]!!.second) }
        scope.launch {
            val r = withContext(Dispatchers.IO) { runCatching { Core.engine.saveDeviceSetup(choices, how) } }
            if (r.isSuccess) { needed = false; DeviceSetupGate.answered() } else { error = "Couldn’t save your storage settings. Try again."; saving = null }
        }
    }

    androidx.compose.ui.window.Dialog(onDismissRequest = {}, properties = DialogProperties(dismissOnBackPress = false, dismissOnClickOutside = false, usePlatformDefaultWidth = false)) {
        val shape = androidx.compose.foundation.shape.RoundedCornerShape(Cl.Radii.xl.dp)
        Column(
            Modifier.padding(20.dp).fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape)
                .verticalScroll(rememberScrollState()).padding(Cl.Spacing.modalCard.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            ClText("Set up storage on this device", Cl.Roles.modalTitle)
            ClText("Your messages live on your devices, never on our servers. Choose how long this phone keeps them.", Cl.Roles.body, ClTone.Secondary)
            recommended.forEach { r ->
                val (m, a) = chosen[r.chatType]!!
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    ClText(labels[r.chatType] ?: r.chatType, Cl.Roles.bodyStrong)
                    chat.cipherline.nativeapp.design.AdaptivePair(
                        first = { mod -> Column(mod) { SubLabel("Messages"); ClSelect(m, { chosen[r.chatType] = it to a }, msgOpts, "${labels[r.chatType]} messages", Modifier.fillMaxWidth(), enabled = saving == null) } },
                        second = { mod -> Column(mod) { SubLabel("Attachments"); ClSelect(a, { chosen[r.chatType] = m to it }, attOpts, "${labels[r.chatType]} attachments", Modifier.fillMaxWidth(), enabled = saving == null) } },
                    )
                }
            }
            ClText("This phone only: not synced to your other devices, not in backups. Change it any time in Settings → Storage — a backup can be restored from there too.", Cl.Roles.caption, ClTone.Tertiary)
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            ClButton(if (saving == "chosen") "Saving…" else "Save", { submit("chosen") }, modifier = Modifier.fillMaxWidth(), enabled = saving == null, loading = saving == "chosen")
            ClButton("Use recommended", { submit("recommended") }, variant = ClButtonVariant.Ghost, modifier = Modifier.fillMaxWidth(), enabled = saving == null, loading = saving == "recommended")
        }
    }
}
