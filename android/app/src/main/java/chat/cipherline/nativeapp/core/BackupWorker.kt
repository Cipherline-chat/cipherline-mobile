package chat.cipherline.nativeapp.core

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.util.Base64
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.security.KeyStore
import java.util.concurrent.TimeUnit
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.BackupRunFfi

/**
 * Encrypted backups, Android side (desktop `driveBackup.ts` local-folder destination).
 *
 * The user picks a folder with the Storage Access Framework; the core only ever sees a LOCAL staging
 * file. A run copies the existing `<name>.enc` from the folder into staging, lets the core skip /
 * update it in place, and — only if it changed — writes the result back as `<name>.enc.new`, checks
 * the size, then swaps it in for the old file. A crash at any point leaves either the previous
 * file or the finished `.enc.new` in the folder, never a half-written `.enc`.
 *
 * Never stored in a backup: the passphrase (Keystore-wrapped, below) and everything in this file.
 */
object BackupConfig {
    private const val PREFS = "cl.backup"
    private fun p(c: Context) = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun treeUri(c: Context): Uri? = p(c).getString("tree", null)?.let(Uri::parse)
    fun folderName(c: Context): String? = p(c).getString("folderName", null)
    fun setFolder(c: Context, uri: Uri?, name: String?) {
        p(c).edit().apply { if (uri == null) remove("tree").remove("folderName") else putString("tree", uri.toString()).putString("folderName", name) }.apply()
    }

    /** Desktop `backupFileBase` default `cipherline-backup-<host>`. */
    fun fileBase(c: Context): String = p(c).getString("base", null) ?: "cipherline-backup-${android.os.Build.MODEL.lowercase().replace(Regex("[^a-z0-9]+"), "-").trim('-')}".trimEnd('-')
    fun setFileBase(c: Context, v: String) = p(c).edit().putString("base", v).apply()
    fun fileName(c: Context) = fileBase(c) + ".enc"

    /** Desktop `BackupCfg.includeAttachments` (default on) and `maxAttachmentBytes` (default 25 MiB, 0 = no limit). */
    fun includeAttachments(c: Context) = p(c).getBoolean("att", true)
    fun setIncludeAttachments(c: Context, v: Boolean) = p(c).edit().putBoolean("att", v).apply()
    fun maxAttachmentBytes(c: Context) = p(c).getLong("attMax", 25L * 1024 * 1024)
    fun setMaxAttachmentBytes(c: Context, v: Long) = p(c).edit().putLong("attMax", v).apply()

    fun enabled(c: Context) = p(c).getBoolean("enabled", false)
    fun setEnabled(c: Context, v: Boolean) = p(c).edit().putBoolean("enabled", v).apply()

    fun lastOkAt(c: Context) = p(c).getLong("lastOk", 0L)
    fun lastAttemptAt(c: Context) = p(c).getLong("lastAttempt", 0L)
    fun lastError(c: Context): String? = p(c).getString("lastError", null)
    fun lastBytes(c: Context) = p(c).getLong("lastBytes", 0L)
    fun lastGeneration(c: Context) = p(c).getLong("lastGen", 0L)
    fun lastSkipped(c: Context) = p(c).getBoolean("lastSkipped", false)
    fun lastRecords(c: Context) = p(c).getInt("lastRecords", 0)

    /** The rollback floor: the sealed (generation, createdAt) this device last wrote at this destination. */
    fun floor(c: Context): Pair<Long, String>? =
        p(c).getString("floorAt", null)?.let { p(c).getLong("floorGen", 0L) to it }

    internal fun recordOk(c: Context, r: BackupRunFfi, bytes: Long) {
        p(c).edit().putLong("lastOk", System.currentTimeMillis()).putLong("lastAttempt", System.currentTimeMillis()).remove("lastError")
            .putLong("lastBytes", bytes).putLong("lastGen", r.generation.toLong()).putBoolean("lastSkipped", r.skipped).putInt("lastRecords", r.records.toInt())
            .putLong("floorGen", r.generation.toLong()).putString("floorAt", r.createdAt).apply()
    }
    internal fun recordFailure(c: Context, msg: String) {
        p(c).edit().putLong("lastAttempt", System.currentTimeMillis()).putString("lastError", msg).apply()
    }
    internal fun recordSkippedKeepsFloor(c: Context, r: BackupRunFfi, bytes: Long) {
        // A skipped run wrote nothing: the file's own sealed mark is the truth (not "now").
        recordOk(c, r, bytes)
    }
}

/** The backup passphrase: AES-256-GCM under a non-exportable Keystore key, like the database key. */
object BackupPass {
    private const val ALIAS = "cl.backup.pass.v1"
    private const val PREFS = "cl.backup.vault"
    private const val ENTRY = "pass"
    private fun key(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getEntry(ALIAS, null) as? KeyStore.SecretKeyEntry)?.let { return it.secretKey }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).setKeySize(256).build())
        return gen.generateKey()
    }
    fun has(c: Context) = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).contains(ENTRY)
    fun save(c: Context, pass: String) {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        val blob = cipher.iv + cipher.doFinal(pass.toByteArray(Charsets.UTF_8))
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(ENTRY, Base64.encodeToString(blob, Base64.NO_WRAP)).commit()
    }
    fun load(c: Context): String? = runCatching {
        val s = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(ENTRY, null) ?: return null
        val blob = Base64.decode(s, Base64.NO_WRAP)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, blob, 0, 12)) }
        String(cipher.doFinal(blob, 12, blob.size - 12), Charsets.UTF_8)
    }.getOrNull()
    fun forget(c: Context) { c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().remove(ENTRY).commit() }
}

class BackupFailure(val kind: String, message: String) : Exception(message)

object BackupRunner {
    /** One run at a time (a scheduled run and "Back up now" must not interleave on the staging file). */
    private val lock = Mutex()

    /** ACC-076: what the running backup is doing, for the Backups pane (desktop's per-destination progress rows). Null = idle. */
    val stage = kotlinx.coroutines.flow.MutableStateFlow<String?>(null)

    private fun docUri(tree: Uri, docId: String) = DocumentsContract.buildDocumentUriUsingTree(tree, docId)
    private fun rootDoc(tree: Uri) = docUri(tree, DocumentsContract.getTreeDocumentId(tree))

    private fun findChild(c: Context, tree: Uri, name: String): Uri? {
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        c.contentResolver.query(children, arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME), null, null, null)?.use { cur ->
            while (cur.moveToNext()) if (cur.getString(1) == name) return docUri(tree, cur.getString(0))
        }
        return null
    }

    /** The folder's display name for the settings row. */
    fun folderLabel(c: Context, tree: Uri): String = runCatching {
        c.contentResolver.query(rootDoc(tree), arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
    }.getOrNull() ?: "Chosen folder"

    /** Does the app still hold the folder grant (a wiped/ejected folder revokes it)? */
    fun folderUsable(c: Context, tree: Uri): Boolean = runCatching {
        c.contentResolver.persistedUriPermissions.any { it.uri == tree && it.isWritePermission } &&
            c.contentResolver.query(rootDoc(tree), arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID), null, null, null)?.use { it.moveToFirst() } == true
    }.getOrDefault(false)

    private fun copy(c: Context, from: Uri, to: File) {
        c.contentResolver.openInputStream(from)!!.use { i -> to.outputStream().use { o -> i.copyTo(o) } }
    }

    /** Copy a picked document (any provider, incl. Drive's) to a private temp file for the core. */
    suspend fun stage(c: Context, uri: Uri, name: String = "restore.enc"): File = withContext(Dispatchers.IO) {
        val dir = File(c.cacheDir, "backup").apply { mkdirs() }
        val f = File(dir, name)
        copy(c, uri, f)
        f
    }

    fun cleanStaging(c: Context) { File(c.cacheDir, "backup").deleteRecursively() }

    /** Back up now. Throws [BackupFailure]; records the outcome in [BackupConfig] either way. */
    suspend fun run(c: Context): BackupRunFfi = lock.withLock {
        withContext(Dispatchers.IO) {
            try {
                if (!Core.isOpen) Core.open(c)
                val tree = BackupConfig.treeUri(c) ?: throw BackupFailure("folder", "Choose a backup folder first.")
                if (!BackupConfig.treeUri(c)!!.let { folderUsable(c, it) }) throw BackupFailure("folder", "Cipherline can no longer reach the backup folder. Choose it again.")
                val pass = BackupPass.load(c) ?: throw BackupFailure("passphrase", "Set a backup passphrase first.")
                stage.value = "Reading the existing backup…"
                val name = BackupConfig.fileName(c)
                val dir = File(c.cacheDir, "backup").apply { mkdirs() }
                val staging = File(dir, "stage.enc").also { it.delete() }
                val existing = findChild(c, tree, name)
                if (existing != null) copy(c, existing, staging)
                stage.value = "Encrypting your messages…"
                val out = try {
                    Core.engine.backupRun(staging.absolutePath, pass, BackupConfig.includeAttachments(c), BackupConfig.maxAttachmentBytes(c).toULong())
                } catch (e: uniffi.cl_ffi.ClException) {
                    val m = e.message?.removePrefix("Failed: ") ?: "Backup failed."
                    throw BackupFailure(uniffi.cl_ffi.backupErrorKind(m), m)
                }
                if (out.skipped) {
                    BackupConfig.recordSkippedKeepsFloor(c, out, staging.length().takeIf { it > 0 } ?: out.bytes.toLong())
                    return@withContext out
                }
                stage.value = "Saving to your folder…"
                publish(c, tree, name, staging, existing)
                BackupConfig.recordOk(c, out, staging.length())
                out
            } catch (e: BackupFailure) {
                BackupConfig.recordFailure(c, e.message ?: "Backup failed.")
                throw e
            } catch (e: Throwable) {
                val msg = e.message?.takeIf { it.isNotBlank() } ?: "Backup failed."
                BackupConfig.recordFailure(c, msg)
                throw BackupFailure("io", msg)
            } finally {
                stage.value = null
                File(c.cacheDir, "backup/stage.enc").delete()
            }
        }
    }

    /** `.enc.new` → verify size → delete old → rename. */
    private fun publish(c: Context, tree: Uri, name: String, staging: File, existing: Uri?) {
        val cr = c.contentResolver
        val tmpName = "$name.new"
        findChild(c, tree, tmpName)?.let { runCatching { DocumentsContract.deleteDocument(cr, it) } }
        val tmp = DocumentsContract.createDocument(cr, rootDoc(tree), "application/octet-stream", tmpName)
            ?: throw BackupFailure("folder", "Could not create a file in the backup folder.")
        cr.openOutputStream(tmp, "wt")!!.use { o -> staging.inputStream().use { it.copyTo(o) } }
        val written = cr.query(tmp, arrayOf(DocumentsContract.Document.COLUMN_SIZE), null, null, null)?.use { if (it.moveToFirst()) it.getLong(0) else -1L } ?: -1L
        if (written != staging.length()) {
            runCatching { DocumentsContract.deleteDocument(cr, tmp) }
            throw BackupFailure("io", "The backup file did not finish writing ($written of ${staging.length()} bytes). The previous backup is untouched.")
        }
        if (existing != null) DocumentsContract.deleteDocument(cr, existing)
        val renamed = DocumentsContract.renameDocument(cr, tmp, name)
        if (renamed == null) throw BackupFailure("io", "Saved the new backup as \"$tmpName\" but could not rename it to \"$name\".")
    }
}

object BackupSchedule {
    private const val WORK = "cl.backup.periodic"
    /** Desktop's local interval is 24 h (`useBackupAutoSchedule.ts`); Android runs it as a periodic job. */
    fun apply(c: Context) {
        val wm = WorkManager.getInstance(c)
        if (!BackupConfig.enabled(c) || BackupConfig.treeUri(c) == null || !BackupPass.has(c)) { wm.cancelUniqueWork(WORK); return }
        val req = PeriodicWorkRequestBuilder<BackupWorker>(24, TimeUnit.HOURS)
            .setConstraints(Constraints.Builder().setRequiresBatteryNotLow(true).build()).build()
        wm.enqueueUniquePeriodicWork(WORK, ExistingPeriodicWorkPolicy.UPDATE, req)
    }
}

class BackupWorker(c: Context, p: WorkerParameters) : CoroutineWorker(c, p) {
    override suspend fun doWork(): Result {
        val c = applicationContext
        if (!BackupConfig.enabled(c)) return Result.success()
        return try {
            Core.open(c)
            if (!Core.engine.isSignedIn()) return Result.success()
            BackupRunner.run(c)
            Result.success()
        } catch (e: BackupFailure) {
            // A missing folder or passphrase will not fix itself; retrying would only burn battery.
            if (e.kind == "io") Result.retry() else Result.failure()
        } catch (e: Throwable) { Result.retry() }
    }
}

internal fun Context.takeTreeGrant(uri: Uri) {
    contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
}
