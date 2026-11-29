package chat.cipherline.nativeapp.ui.auth

import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import chat.cipherline.nativeapp.core.BackupConfig
import chat.cipherline.nativeapp.core.BackupPass
import chat.cipherline.nativeapp.core.BackupSchedule
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.Push
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import uniffi.cl_ffi.ClException
import uniffi.cl_ffi.SignInOutcome

/**
 * A DIFFERENT account is signing in or signing up on a phone that still holds another account's
 * data. Core reports it as the typed `ClException.AccountSwitchRequired` (sign-in, at the earliest
 * point the server names the account: after the password, BEFORE any 2FA code) or the UI asks
 * first via `previousAccount()` (sign-up: a new account is always a different one, so before the
 * form is even submitted).
 */
fun Throwable.isAccountSwitch(): Boolean = this is ClException.AccountSwitchRequired

/** Confirm: core erases the old account's store, then the held-back sign-in continues. */
suspend fun confirmAccountSwitch(context: Context): SignInOutcome {
    val out = Core.engine.confirmAccountSwitch()
    AccountSwitchLocal.wipe(context)
    return out
}

/** Sign-up over another account's data, confirmed. */
suspend fun wipePreviousAccount(context: Context) {
    Core.engine.wipePreviousAccount()
    AccountSwitchLocal.wipe(context)
}

/** What lives outside the core's database and belongs to the previous account. */
object AccountSwitchLocal {
    fun wipe(context: Context) {
        val app = context.applicationContext
        // Banners of the old account's conversations.
        runCatching { Push.signedOut(app) }
        // The backup schedule, its folder grant + floor, and the Keystore-wrapped backup passphrase.
        runCatching { BackupPass.forget(app) }
        runCatching { java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry("cl.backup.pass.v1") }
        runCatching {
            app.getSharedPreferences("cl.backup", Context.MODE_PRIVATE).edit().clear().commit()
            BackupSchedule.apply(app)
        }
        // Decrypted copies made for sharing/clipboard.
        runCatching { app.cacheDir.resolve("shared").deleteRecursively() }
        // PRIV-09: provider cookies / storage an embed player left in the shared WebView jar belong to the previous account's plays.
        runCatching { chat.cipherline.nativeapp.ui.EmbedWebData.clearShared() }
        // Plaintext copies of files shared in from other apps (security review S-5).
        runCatching { app.filesDir.resolve("share-in").deleteRecursively() }
        runCatching { app.cacheDir.resolve("backup").deleteRecursively() }
        // security-3 L-9: a pending crash report (exception class, a short message, code locations) belongs to the account that crashed.
        runCatching { chat.cipherline.nativeapp.ui.CrashReporter.clear(app) }
    }

    /**
     * The account was DELETED on the server (security-3 P-08): the core has already erased its store and media; this scrubs the platform
     * leftovers too. Off the main thread: it touches preferences, the Keystore and WorkManager.
     */
    fun wipeInBackground(context: Context) {
        val app = context.applicationContext
        kotlin.concurrent.thread(name = "cl-wipe-deleted") { wipe(app) }
    }
}

/**
 * The confirmation. Mobile-dialog rules: a title that names the decision, a body that says whose
 * data, what is removed, what is NOT removed and how to keep it, a destructive confirm and Cancel.
 */
@Composable
fun AccountSwitchDialog(previousName: String?, busy: Boolean, onConfirm: () -> Unit, onCancel: () -> Unit) {
    Dialog(onDismissRequest = { if (!busy) onCancel() }, properties = DialogProperties(dismissOnBackPress = !busy, dismissOnClickOutside = false)) {
        Column(
            Modifier.background(Cl.Colors.deep, RoundedCornerShape(Cl.Radii.xl.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(Cl.Radii.xl.dp))
                .padding(Cl.Spacing.modalCard.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ClText("Switch accounts on this phone?", Cl.Roles.modalTitle)
            Column(Modifier.heightIn(max = 340.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                // usability2: with no stored name the old copy read "another account’s account itself…".
                val named = previousName?.takeIf { it.isNotBlank() }?.let { "@$it" }
                ClText("This phone still has ${named?.let { "$it’s" } ?: "another account’s"} data. To continue as a different account, it will be removed from this phone: their messages that are kept only here, their keys and their settings.", Cl.Roles.body, ClTone.Secondary)
                ClText("${named?.let { "$it’s account" } ?: "That account"} itself is not deleted. You can sign in to it again later, but messages live only on devices: the old chats come back on this phone only from a backup or another signed-in device.", Cl.Roles.body, ClTone.Secondary)
                ClText("Want to keep a copy first? Cancel, sign in to ${named ?: "that account"} again and make a backup.", Cl.Roles.body, ClTone.Secondary)
            }
            // Stacked, full width: the destructive label never truncates and both targets are thumb-sized.
            Column(Modifier.fillMaxWidth().padding(top = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton("Remove and continue", onConfirm, variant = ClButtonVariant.Danger, loading = busy, fullWidth = true)
                ClButton("Cancel", onCancel, variant = ClButtonVariant.Ghost, enabled = !busy, fullWidth = true)
            }
        }
    }
}
