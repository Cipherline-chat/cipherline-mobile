package chat.cipherline.nativeapp.near

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.ui.Alignment
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import chat.cipherline.nativeapp.design.ClIcons
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.rememberClSheet
import chat.cipherline.nativeapp.ui.BackupRestoreSheet

/**
 * After signing in on a device with no history: "Bring your history over?" (desktop `SignInHistoryPrompt`, strings `s.*`). Transfer starts the own-device LAN transfer
 * (contract section 7: the picker, the other device's "Send your history to <phone>?", then the banner with pause / resume / keep what
 * arrived), the only way history moves between devices now. The retired server-relayed sync has no entry point and no fallback.
 */
@Composable
fun HistoryOfferSheet(onDone: () -> Unit) {
    var restore by remember { mutableStateOf(false) }
    val fresh = { Core.engine.dismissHistoryPrompt(); Core.engine.dismissBackupOffer() }
    // New phone, the old one gone: restore the encrypted backup file instead (its own sheet).
    if (restore) { BackupRestoreSheet(onDone = { fresh(); onDone() }); return }
    val sheet = rememberClSheet(onDone)
    ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 20.dp).padding(top = 4.dp, bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)) {
            // This phone <- your other device: the same picture the picker and the holder's sheet use.
            Box(Modifier.fillMaxWidth().padding(vertical = 6.dp), contentAlignment = Alignment.Center) { DevicePair(NearIcons.Smartphone, NearIcons.Laptop) }
            ClText(S.sT, Cl.Roles.modalTitle, align = TextAlign.Center, modifier = Modifier.fillMaxWidth().semantics { heading() })
            ClText(S.sS, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth())
            HintRow(S.sNet, NearIcons.Wifi)
            // Transfer = a path is chosen: the first-run "Restore from a backup?" offer must not pop up over the picker (found live on iOS);
            // the picker and Settings › Storage still offer the restore.
            // Stacked, full width, primary first and thumb-reachable at the bottom of the sheet.
            ClButton(S.sGo, { Core.engine.dismissBackupOffer(); sheet.close { NearNav.pick.value = true } }, fullWidth = true, icon = ClIcons.Download)
            ClButton(S.sRestore, { restore = true }, variant = ClButtonVariant.Ghost, fullWidth = true)
            ClButton(S.sFresh, { sheet.close { fresh() } }, variant = ClButtonVariant.Ghost, fullWidth = true)
        }
    }
}
