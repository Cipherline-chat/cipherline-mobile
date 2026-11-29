package chat.cipherline.nativeapp.ui

import android.content.Context
import android.security.keystore.KeyPermanentlyInvalidatedException
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.KeyVault
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import java.security.KeyStore

// Desktop `StorageLockedScreen`, `StorageCorruptedScreen`, `StorageReadFailedScreen`, for the PHONE's
// keystore model. The database key is wrapped by a non-exportable Android Keystore key, so there is
// NO recovery key to enter (owner decision: the exportable recovery key is dropped on mobile).
// What replaces it: "Try again" (a Keystore that is merely not ready yet), and "Start fresh" behind a
// confirm — which erases this phone's local store and signs in again (history comes back from a
// backup or another device). Nothing is ever erased, and no new identity is ever minted, silently.

sealed interface StorageProblem {
    /** The Keystore key that wraps the database key is gone or unusable (new phone via a restore, lock screen removed, a reset). */
    data object Locked : StorageProblem
    /** The key is fine but the database file can't be read as a database (an interrupted write, disk trouble). */
    data object Corrupted : StorageProblem
    /** A read / decrypt hiccup that retrying usually fixes. */
    data class ReadFailed(val detail: String) : StorageProblem
}

object StorageGuard {
    private const val PREFS = "cl.vault"
    private const val ENTRY = "db_key_wrapped"
    private const val ALIAS = "cl.db.wrap.v1"

    /** Open the engine, or say why it can't be. Null = open and ready. Never mints a key over an existing database. */
    fun open(context: Context): StorageProblem? {
        if (Core.isOpen) return null
        val db = context.filesDir.resolve("core.db")
        val hadWrappedKey = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).contains(ENTRY)
        // A database with no wrapped key to open it: the key is lost. Do NOT generate a new one.
        if (db.exists() && !hadWrappedKey) return StorageProblem.Locked
        try {
            KeyVault.databaseKey(context).fill(0)
        } catch (e: Throwable) {
            return classifyKeyFailure(e)
        }
        return try {
            Core.open(context); null
        } catch (e: Throwable) {
            val m = (e.message ?: "").lowercase()
            // The core words a wrong key AND a damaged file the same way ("could not be opened with this key");
            // the key itself unwrapped fine above, so it is the file.
            if ("could not be opened" in m || "not a database" in m || "malformed" in m || "corrupt" in m || "file is" in m) StorageProblem.Corrupted
            else StorageProblem.ReadFailed(e.javaClass.simpleName)
        }
    }

    private fun classifyKeyFailure(e: Throwable): StorageProblem {
        var t: Throwable? = e
        while (t != null) {
            if (t is KeyPermanentlyInvalidatedException || t is java.security.UnrecoverableKeyException || t is javax.crypto.AEADBadTagException ||
                t is javax.crypto.BadPaddingException || t is java.security.InvalidKeyException) return StorageProblem.Locked
            t = t.cause
        }
        // KeyStoreException / ProviderException: the Keystore itself isn't answering — often transient.
        return StorageProblem.ReadFailed(e.javaClass.simpleName)
    }

    /** "Start fresh": erase this phone's local encrypted store and its Keystore key. Local only. */
    fun startFresh(context: Context) {
        val dir = context.filesDir
        listOf("core.db", "core.db-wal", "core.db-shm", "core.db-journal").forEach { dir.resolve(it).delete() }
        dir.resolve("media").deleteRecursively()
        dir.resolve("crash").deleteRecursively()
        dir.resolve("share-in").deleteRecursively()
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().clear().commit()
        runCatching { KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry(ALIAS) }
    }
}

@Composable
fun StorageProblemScreen(problem: StorageProblem, onRetry: () -> Unit, onFresh: () -> Unit) {
    var confirming by remember { mutableStateOf(false) }
    val (title, body, danger) = when (problem) {
        StorageProblem.Locked -> Triple("Storage couldn’t be unlocked",
            "Your encrypted data is still on this phone, but this phone’s secure storage couldn’t open it — this happens after a phone reset, a restore onto a new phone, or removing the screen lock. Cipherline keeps no recovery key on a phone.", true)
        StorageProblem.Corrupted -> Triple("Local storage looks corrupted",
            "This phone’s encrypted data file couldn’t be read — usually caused by an interrupted write or a storage problem. Nothing has been deleted yet.", true)
        is StorageProblem.ReadFailed -> Triple("Couldn’t read your data on this phone",
            "Nothing was deleted. Trying again is usually all it takes.", false)
    }
    Box(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(24.dp), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(18.dp)) {
            Box(Modifier.clip(RoundedCornerShape(18.dp)).background(Cl.Colors.flash.copy(alpha = 0.12f)).border(1.dp, Cl.Colors.flash.copy(alpha = 0.3f), RoundedCornerShape(18.dp)).padding(16.dp)) {
                ClIcon(if (problem is StorageProblem.Locked) ClIcons.ShieldAlert else ClIcons.Warning, 28.dp, Cl.Colors.flash)
            }
            ClText(title, Cl.Roles.modalTitle)
            ClText(body, Cl.Roles.body, ClTone.Secondary)
            val shape = RoundedCornerShape(Cl.Radii.xl.dp)
            Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                ClButton("Try again", onRetry, modifier = Modifier.fillMaxWidth())
                if (danger) {
                    Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border))
                    if (!confirming) {
                        ClText(if (problem is StorageProblem.Locked) "Can’t unlock it? You can start fresh — this phone’s local data is erased and you sign in again (restore a backup afterward if you have one)."
                            else "If trying again doesn’t help you can start fresh — this phone’s local data is erased and you sign in again (restore a backup afterward if you have one).", Cl.Roles.caption, ClTone.Tertiary)
                        ClButton("Start fresh", { confirming = true }, variant = ClButtonVariant.Ghost, modifier = Modifier.fillMaxWidth())
                    } else {
                        ClText("This permanently erases the encrypted data on this phone. It can’t be undone. Your other devices and your contacts are unaffected.", Cl.Roles.bodySm, ClTone.Careful)
                        ClButton("Erase & start fresh", onFresh, variant = ClButtonVariant.Danger, modifier = Modifier.fillMaxWidth())
                        ClButton("Cancel", { confirming = false }, variant = ClButtonVariant.Ghost, modifier = Modifier.fillMaxWidth())
                    }
                } else {
                    ClText("This phone can’t continue without its data, so there is nothing to “continue anyway” into. Your stored data stays exactly as it is for next time.", Cl.Roles.caption, ClTone.Tertiary)
                }
            }
        }
    }
}

/**
 * Desktop DangerPane, after "Delete forever": the account is gone on the server, so this phone's local
 * copy (chats, keys, attachments) is erased too — then the app restarts into the sign-in screen.
 */
@Composable
fun AccountDeletedDialog() {
    val context = androidx.compose.ui.platform.LocalContext.current
    SettingsDialog(onDismiss = {}) {
        ClText("Account deleted", Cl.Roles.modalTitle)
        ClText("Your account and its data were erased from our servers. Tap Done to erase this phone’s copy of your chats and keys too.", Cl.Roles.body, ClTone.Secondary)
        ClButton("Done", {
            StorageGuard.startFresh(context.applicationContext)
            val launch = context.packageManager.getLaunchIntentForPackage(context.packageName)?.addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK or android.content.Intent.FLAG_ACTIVITY_CLEAR_TASK)
            if (launch != null) context.startActivity(launch)
            // The engine still holds the deleted files open: a fresh process is the clean way back in.
            Runtime.getRuntime().exit(0)
        }, modifier = Modifier.fillMaxWidth())
    }
}
