package chat.cipherline.nativeapp.ui

import android.content.Context
import android.net.Uri
import android.text.format.DateUtils
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.BackupConfig
import chat.cipherline.nativeapp.core.BackupFailure
import chat.cipherline.nativeapp.core.BackupPass
import chat.cipherline.nativeapp.core.BackupRunner
import chat.cipherline.nativeapp.core.BackupSchedule
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.takeTreeGrant
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private fun ago(ms: Long): String = DateUtils.getRelativeTimeSpanString(ms, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS).toString()

private fun size(b: Long): String = when {
    b >= 1 shl 20 -> "%.1f MB".format(b / 1048576.0)
    b >= 1 shl 10 -> "%.0f KB".format(b / 1024.0)
    else -> "$b B"
}

/**
 * Settings → Storage → Backups (desktop BackupSection, local-folder destination). One encrypted
 * `<name>.enc` in a folder the user picks with the system folder picker; "Back up now", a 24 h
 * schedule, and restore from any backup file — including one a desktop wrote to Google Drive, which
 * the picker opens straight from Drive (no Drive sign-in needed in this app).
 */
@Composable
fun BackupsCard() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var tick by remember { mutableIntStateOf(0) }
    var running by remember { mutableStateOf(false) }
    var showPass by remember { mutableStateOf(false) }
    var showRestore by remember { mutableStateOf(false) }
    var confirmForget by remember { mutableStateOf(false) }
    var folderMissing by remember { mutableStateOf(false) }

    val tree = remember(tick) { BackupConfig.treeUri(context) }
    val hasPass = remember(tick) { BackupPass.has(context) }
    val folderName = remember(tick) { BackupConfig.folderName(context) }
    val lastOk = remember(tick) { BackupConfig.lastOkAt(context) }
    val lastErr = remember(tick) { BackupConfig.lastError(context) }
    val auto = remember(tick) { BackupConfig.enabled(context) }
    androidx.compose.runtime.LaunchedEffect(tick, tree) {
        folderMissing = tree != null && withContext(Dispatchers.IO) { !BackupRunner.folderUsable(context, tree) }
    }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        runCatching { context.takeTreeGrant(uri) }
        BackupConfig.setFolder(context, uri, BackupRunner.folderLabel(context, uri))
        BackupSchedule.apply(context)
        tick++
    }

    SdCard("Backups", info = "One encrypted file, readable only with your backup passphrase. The desktop app can restore it too.") {
        // Status
        val statusDesc = when {
            lastErr != null -> lastErr
            lastOk > 0 -> "${ago(lastOk)} · ${size(BackupConfig.lastBytes(context))} · ${BackupConfig.lastRecords(context)} records" + if (BackupConfig.lastSkipped(context)) " · nothing had changed" else ""
            else -> "No backup yet."
        }
        SdRow(if (lastErr != null) "Last backup failed" else "Last backup", value = if (lastErr != null) null else statusDesc, note = if (lastErr != null) statusDesc else null, noteTone = SdTone.Flash, icon = if (lastErr != null) ClIcons.Warning else ClIcons.Backup, tone = if (lastErr != null) SdTone.Flash else SdTone.Lume, first = true)
        // Folder
        SdRow("Backup folder", value = when {
            tree == null -> "Not chosen"
            folderMissing -> null
            else -> "${folderName ?: "Chosen folder"} · ${BackupConfig.fileName(context)}"
        }, note = if (folderMissing) "Lost access to “${folderName ?: "the folder"}”. Choose it again." else null, noteTone = SdTone.Flash, icon = ClIcons.Folder, tone = if (folderMissing) SdTone.Flash else SdTone.Lume, control = {
            ClButton(if (tree == null || folderMissing) "Choose" else "Change", { picker.launch(null) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
        // Passphrase
        SdRow("Backup passphrase", value = if (hasPass) "Saved in this phone’s keystore" else "Not set", info = "If you forget it, no one — including us — can open your backups. A few unrelated words work well.", icon = ClIcons.Key, control = {
            ClButton(if (hasPass) "Change" else "Set", { showPass = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
        // What goes in (desktop: "Include attachments", max size)
        val att = remember(tick) { BackupConfig.includeAttachments(context) }
        SdRow("Include attachments", icon = ClIcons.Attach, control = {
            ClToggle(att, { BackupConfig.setIncludeAttachments(context, it); tick++ })
        })
        if (att) {
            val caps = listOf(5L, 10L, 25L, 100L, 0L)
            val cur = BackupConfig.maxAttachmentBytes(context) / (1024 * 1024)
            SdRow("Largest attachment", icon = ClIcons.File, control = {
                chat.cipherline.nativeapp.design.ClSelect(cur, { BackupConfig.setMaxAttachmentBytes(context, it * 1024 * 1024); tick++ },
                    caps.map { chat.cipherline.nativeapp.design.SdOption(it, if (it == 0L) "No limit" else "$it MB") }, "Largest attachment")
            })
        }
        // Back up now
        val ready = tree != null && hasPass && !folderMissing
        val stage by BackupRunner.stage.collectAsState()
        SdRow("Back up now", value = stage, note = if (stage == null && !ready) "Choose a folder and set a passphrase first." else null, icon = ClIcons.Upload, enabled = ready, control = {
            ClButton("Back up", {
                running = true
                scope.launch {
                    runCatching { BackupRunner.run(context) }
                    running = false; tick++
                }
            }, size = ClButtonSize.Sm, enabled = ready && !running, loading = running)
        })
        // Schedule
        SdRow("Back up automatically", value = "Every 24 hours", info = "When the battery isn’t low. Android picks the exact time, so Back up now is the sure way.", icon = ClIcons.Clock, enabled = ready, control = {
            ClToggle(auto && ready, { BackupConfig.setEnabled(context, it); BackupSchedule.apply(context); tick++ }, enabled = ready)
        })
        // Restore
        SdRow("Restore from a backup file", info = "A .enc file from this phone or the desktop app (including its Google Drive copy). History is merged in; nothing is deleted.", icon = ClIcons.Download, control = {
            ClButton("Restore", { showRestore = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
        if (hasPass) SdRow("Forget passphrase", info = "Stops automatic backups on this phone. Existing backup files are kept.", icon = ClIcons.Trash, tone = SdTone.Flash, control = {
            ClButton("Forget", { confirmForget = true }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
        })
    }
    if (showPass) BackupPassphraseSheet(onDone = { showPass = false; BackupSchedule.apply(context); tick++ })
    if (showRestore) BackupRestoreSheet(onDone = { showRestore = false; tick++ })
    if (confirmForget) ConfirmSheet(
        "Forget the backup passphrase?",
        "This phone will stop backing up automatically until you set a passphrase again. Files already in your backup folder stay as they are, and still need this passphrase to open — write it down somewhere safe first if you haven’t.",
        "Forget passphrase",
        onCancel = { confirmForget = false },
        onConfirm = { BackupPass.forget(context); BackupConfig.setEnabled(context, false); BackupSchedule.apply(context); confirmForget = false; tick++ },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ConfirmSheet(title: String, body: String, action: String, onCancel: () -> Unit, onConfirm: () -> Unit) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onCancel)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onCancel: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText(title, Cl.Roles.modalTitle)
            ClText(body, Cl.Roles.body, ClTone.Secondary)
            chat.cipherline.nativeapp.design.ClButtonRow {   // usability2 #3: side by side when both labels fit, else stacked
                ClButton("Cancel", onCancel, variant = ClButtonVariant.Ghost)
                ClButton(action, onConfirm, variant = ClButtonVariant.Danger)
            }
        }
    }
}

/** Set or change the passphrase: strength rule = desktop's (zxcvbn ≥ 3), typed twice, never shown again. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BackupPassphraseSheet(onDone: () -> Unit) {
    val context = LocalContext.current
    var pass by remember { mutableStateOf("") }
    var again by remember { mutableStateOf("") }
    var problem by remember { mutableStateOf<String?>(null) }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDone)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDone: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().imePadding().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText("Backup passphrase", Cl.Roles.modalTitle)
            ClText("This encrypts your backup file. Anyone who gets the file can try guesses offline, so use a few unrelated words. Cipherline can’t recover it — if you forget it, the backups can’t be opened.", Cl.Roles.body, ClTone.Secondary)
            ClInput(pass, { pass = it; problem = null }, label = "Passphrase", secure = true, error = problem)
            ClInput(again, { again = it }, label = "Type it again", secure = true, error = if (again.isNotEmpty() && again != pass) "These don’t match." else null)
            chat.cipherline.nativeapp.design.ClButtonRow {   // usability2 #3: side by side when both labels fit, else stacked
                ClButton("Cancel", onDone, variant = ClButtonVariant.Ghost)
                ClButton("Save", {
                    val saved = BackupPass.load(context)
                    val words = listOfNotNull(runCatching { Core.me }.getOrNull())
                    val msg = uniffi.cl_ffi.backupPassphraseProblem(pass, saved, words)
                    if (msg.isNotEmpty()) problem = msg else { BackupPass.save(context, pass); onDone() }
                }, enabled = pass.isNotEmpty() && pass == again)
            }
        }
    }
}

private enum class RestoreStep { Pick, Passphrase, Stale, Working, Done }

/**
 * Restore from a backup file — Settings → Backups, and the new-phone offer at first sign-in. The
 * file is copied to a private temp file, opened (passphrase + account check, so a wrong passphrase or
 * another account's backup is refused with nothing changed), then merged in one transaction.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BackupRestoreSheet(onDone: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var step by remember { mutableStateOf(RestoreStep.Pick) }
    var fileName by remember { mutableStateOf<String?>(null) }
    var staged by remember { mutableStateOf<java.io.File?>(null) }
    var pass by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var info by remember { mutableStateOf<uniffi.cl_ffi.BackupInfoFfi?>(null) }
    var result by remember { mutableStateOf<uniffi.cl_ffi.BackupRestoredFfi?>(null) }
    DisposableEffect(Unit) { onDispose { BackupRunner.cleanStaging(context) } }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            error = null
            val f = runCatching { BackupRunner.stage(context, uri) }.getOrNull()
            if (f == null) { error = "Couldn’t read that file."; return@launch }
            staged = f
            fileName = displayName(context, uri)
            step = RestoreStep.Passphrase
        }
    }

    fun run(skipStale: Boolean) {
        val f = staged ?: return
        error = null
        step = RestoreStep.Working
        scope.launch {
            try {
                val i = Core.engine.backupOpen(f.absolutePath, pass)
                info = i
                if (!i.sameAccount) { step = RestoreStep.Passphrase; error = "This backup belongs to a different account — refusing to restore."; return@launch }
                val floor = BackupConfig.floor(context)
                if (!skipStale && floor != null && i.format.startsWith("v") && i.createdAt.isNotEmpty() &&
                    uniffi.cl_ffi.backupStaleReason(floor.first.toULong(), floor.second, i.generation, i.createdAt).isNotEmpty()) {
                    step = RestoreStep.Stale; return@launch
                }
                result = Core.engine.backupRestore(f.absolutePath, pass)
                step = RestoreStep.Done
            } catch (e: Throwable) {
                step = RestoreStep.Passphrase
                error = e.say("Couldn’t restore this backup.")
            }
        }
    }

    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDone, canDismiss = { step != RestoreStep.Working })
    // usability2 #4: Cancel / Done slide the sheet away; nothing dismisses it mid-restore.
    @Suppress("NAME_SHADOWING") val onDone: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().imePadding().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            when (step) {
                RestoreStep.Pick -> {
                    ClText("Restore from a backup", Cl.Roles.modalTitle)
                    ClText("Choose a Cipherline backup file (.enc) — one this phone made, or one from the desktop app. A copy the desktop saved to Google Drive shows up in the file picker under Drive. Your history is merged into this phone; nothing here is deleted.", Cl.Roles.body, ClTone.Secondary)
                    error?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
                    chat.cipherline.nativeapp.design.ClButtonRow {   // usability2 #3: side by side when both labels fit, else stacked
                        ClButton("Cancel", onDone, variant = ClButtonVariant.Ghost)
                        ClButton("Choose file", { picker.launch(arrayOf("*/*")) }, icon = ClIcons.Folder)
                    }
                }
                RestoreStep.Passphrase -> {
                    ClText("Enter the backup passphrase", Cl.Roles.modalTitle)
                    ClText(fileName ?: "Backup file", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                    ClInput(pass, { pass = it; error = null }, label = "Passphrase", secure = true, error = error)
                    chat.cipherline.nativeapp.design.ClButtonRow {   // usability2 #3: side by side when both labels fit, else stacked
                        ClButton("Other file", { error = null; pass = ""; step = RestoreStep.Pick }, variant = ClButtonVariant.Ghost)
                        ClButton("Restore", { run(false) }, enabled = pass.isNotEmpty())
                    }
                }
                RestoreStep.Stale -> {
                    ClText("This backup looks older", Cl.Roles.modalTitle)
                    ClText("It was made ${info?.createdAt?.take(10) ?: "earlier"}, before the last backup this phone saved to that folder. That is expected if you went back to an earlier copy on purpose. Restoring only adds messages this phone is missing.", Cl.Roles.body, ClTone.Secondary)
                    chat.cipherline.nativeapp.design.ClButtonRow {   // usability2 #3: side by side when both labels fit, else stacked
                        ClButton("Cancel", onDone, variant = ClButtonVariant.Ghost)
                        ClButton("Restore anyway", { run(true) })
                    }
                }
                RestoreStep.Working -> {
                    ClText("Restoring…", Cl.Roles.modalTitle)
                    ClText("Decrypting and merging your history. This can take a minute for a large backup.", Cl.Roles.body, ClTone.Secondary)
                    ClButton("Restoring…", {}, Modifier.fillMaxWidth(), loading = true, enabled = false)
                }
                RestoreStep.Done -> {
                    val r = result
                    ClText("Backup restored", Cl.Roles.modalTitle)
                    ClText(
                        if (r == null) "Done." else "%,d message%s restored across %,d chat%s.%s%s%s".format(
                            r.messages.toLong(), if (r.messages == 1u) "" else "s", r.conversations.toLong(), if (r.conversations == 1u) "" else "s",
                            if (r.duplicates > 0u) " ${r.duplicates} were already on this phone." else "",
                            if (r.blobsApplied > 0u) " ${r.blobsApplied} GIF, emoji or file${if (r.blobsApplied == 1u) "" else "s"} restored." else "",
                            if (r.settingsApplied > 0u) " ${r.settingsApplied} settings restored." else "",
                        ),
                        Cl.Roles.body, ClTone.Secondary,
                    )
                    if (r != null && r.bloblRecordsNote() != null) ClText(r.bloblRecordsNote()!!, Cl.Roles.caption, ClTone.Tertiary)
                    ClButton("Done", onDone, Modifier.fillMaxWidth())
                }
            }
        }
    }
}

private fun uniffi.cl_ffi.BackupRestoredFfi.bloblRecordsNote(): String? =
    if (blobRecordsNotApplied > 0u) "$blobRecordsNotApplied GIF, emoji or file record${if (blobRecordsNotApplied == 1u) "" else "s"} in the backup couldn’t be restored (damaged, or already on this phone under another key)." else null

private fun displayName(c: Context, uri: Uri): String? =
    runCatching { c.contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null } }.getOrNull()

/** First sign-in on a phone with no history: restore from a backup file, or start fresh. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BackupOfferSheet(onDone: () -> Unit) {
    var restore by remember { mutableStateOf(false) }
    if (restore) { BackupRestoreSheet(onDone = { Core.engine.dismissBackupOffer(); onDone() }); return }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet({ Core.engine.dismissBackupOffer(); onDone() })
    @Suppress("NAME_SHADOWING") val onDone: () -> Unit = { sheet.close() }   // usability2 #4
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText("Restore from a backup?", Cl.Roles.modalTitle)
            ClText("This phone has no messages yet. If you saved an encrypted backup file — from this app or the desktop app — you can bring your history back now. You’ll need your backup passphrase.", Cl.Roles.body, ClTone.Secondary)
            chat.cipherline.nativeapp.design.ClButtonRow {   // usability2 #3: side by side when both labels fit, else stacked
                ClButton("Not now", { onDone() }, variant = ClButtonVariant.Ghost)
                ClButton("Choose file", { restore = true }, icon = ClIcons.Folder)
            }
            ClText("You can do this later in Settings → Storage → Backups.", Cl.Roles.caption, ClTone.Tertiary)
        }
    }
}
