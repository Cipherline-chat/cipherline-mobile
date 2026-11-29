package chat.cipherline.nativeapp.core

import android.content.Context
import android.security.keystore.KeyProperties
import android.util.Base64
import chat.cipherline.nativeapp.core.ClLog as Log
import org.json.JSONObject
import uniffi.cl_ffi.RnImportReportFfi
import uniffi.cl_ffi.RnPathsFfi
import uniffi.cl_ffi.RnSessionFfi
import uniffi.cl_ffi.rnImportCleanup
import uniffi.cl_ffi.rnImportDetect
import uniffi.cl_ffi.rnImportRun
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Phase 6: the native app replaces the React Native app under the same app id, so on first launch
 * it takes over RN's account (docs/MIGRATION.md). This file only LOCATES the RN files and unwraps
 * the expo-secure-store values with the Android Keystore; all parsing and the database work is in
 * the Rust core (`rn_import_*`). RN's files are read, never modified. Nothing here logs a value.
 */
object RnMigration {
    private const val TAG = "RnMigration"
    private const val PREFS = "cl.rnmigration"
    private const val DONE = "done"
    private const val IMPORTED_AT = "imported_at_ms"
    private const val CLEANUP_AFTER_MS = 7L * 24 * 60 * 60 * 1000

    // expo-secure-store (SecureStoreModule.kt): prefs file "SecureStore", pref key "<service>-<key>",
    // service defaults to "key_v1"; AndroidKeyStore alias "AES/GCM/NoPadding:<service>[:keystoreUnauthenticated]".
    private const val SECURE_PREFS = "SecureStore"
    private const val SERVICE = "key_v1"

    private fun paths(context: Context) = RnPathsFfi(
        mmkvDir = context.filesDir.resolve("mmkv").absolutePath,
        dbDir = context.getDatabasePath("x").parentFile!!.absolutePath,
    )

    private fun secureKeyStore(): KeyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    /** Decrypt one expo-secure-store entry, or null when absent / unreadable. */
    private fun secureGet(context: Context, key: String): ByteArray? {
        val prefs = context.getSharedPreferences(SECURE_PREFS, Context.MODE_PRIVATE)
        val raw = prefs.getString("$SERVICE-$key", null) ?: prefs.getString(key, null) ?: return null
        return runCatching {
            val item = JSONObject(raw)
            if (item.optString("scheme") != "aes") return null
            val alias = "AES/GCM/NoPadding:$SERVICE" + if (item.optBoolean("usesKeystoreSuffix", false)) ":keystoreUnauthenticated" else ""
            val secret = (secureKeyStore().getEntry(alias, null) as? KeyStore.SecretKeyEntry)?.secretKey ?: return null
            val iv = Base64.decode(item.getString("iv"), Base64.DEFAULT)
            val ct = Base64.decode(item.getString("ct"), Base64.DEFAULT)
            val c = Cipher.getInstance("AES/GCM/NoPadding")
            c.init(Cipher.DECRYPT_MODE, secret as SecretKey, GCMParameterSpec(item.getInt("tlen"), iv))
            c.doFinal(ct)
        }.onFailure { Log.w(TAG, "secure-store entry unreadable") }.getOrNull()
    }

    private fun secureString(context: Context, key: String): String? = secureGet(context, key)?.let { String(it, Charsets.UTF_8).also { _ -> it.fill(0) } }

    private fun flags(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** True when RN data may still need importing (cheap: flag + file checks, no keys). */
    fun pending(context: Context): Boolean {
        if (flags(context).getBoolean(DONE, false)) return false
        val sp = context.getSharedPreferences(SECURE_PREFS, Context.MODE_PRIVATE)
        if (!sp.contains("$SERVICE-cl.session.userId") && !sp.contains("cl.session.userId")) return false
        val uid = secureString(context, "cl.session.userId") ?: return false
        return rnImportDetect(paths(context), uid) != null
    }

    /**
     * Run (or resume) the import into the native database. Call BEFORE the engine opens it.
     * `dbKey` is the native KeyVault key (never the RN key). Returns null when there was nothing to do.
     */
    fun runIfNeeded(context: Context, dbKey: ByteArray): RnImportReportFfi? {
        if (flags(context).getBoolean(DONE, false)) {
            maybeCleanup(context, dbKey)
            return null
        }
        val uid = secureString(context, "cl.session.userId") ?: return null
        if (rnImportDetect(paths(context), uid) == null) return null
        val master = secureGet(context, "cl.master.v1")?.let { Base64.decode(String(it, Charsets.UTF_8).trim(), Base64.DEFAULT).also { _ -> it.fill(0) } }
            ?: run { Log.w(TAG, "no master key; skipping import"); flags(context).edit().putBoolean(DONE, true).apply(); return null }
        val access = secureString(context, "cl.session.accessToken").orEmpty()
        val refresh = secureString(context, "cl.session.refreshToken").orEmpty()
        val report = try {
            rnImportRun(
                masterKey = master,
                session = RnSessionFfi(userId = uid, deviceId = secureString(context, "cl.session.deviceId"), accessToken = access, refreshToken = refresh),
                rnPaths = paths(context),
                nativeDbPath = context.filesDir.resolve("core.db").absolutePath,
                nativeDbKey = dbKey.copyOf(),
            )
        } finally {
            master.fill(0)
        }
        // Counts and outcome only — never values.
        Log.i(TAG, "rn import: ${report.outcome} identity=${report.identityImported} messages=${report.messages} channel=${report.channelMessages} skipped=${report.skippedMessages}")
        when (report.outcome) {
            "history_partial" -> Unit // retried on the next launch (the core gives up after three)
            else -> {
                flags(context).edit().putBoolean(DONE, true).apply()
                if (report.outcome == "imported") flags(context).edit().putLong(IMPORTED_AT, System.currentTimeMillis()).apply()
            }
        }
        return report
    }

    /**
     * Once the import is `done` and a week old, remove RN's leftovers: its files (the core checks
     * its own `done` marker and the user), the secure-store entries and the Keystore key.
     */
    private fun maybeCleanup(context: Context, dbKey: ByteArray) {
        val at = flags(context).getLong(IMPORTED_AT, 0L)
        if (at == 0L || System.currentTimeMillis() - at < CLEANUP_AFTER_MS) return
        val uid = secureString(context, "cl.session.userId") ?: run { flags(context).edit().remove(IMPORTED_AT).apply(); return }
        val removed = rnImportCleanup(paths(context), uid, context.filesDir.resolve("core.db").absolutePath, dbKey.copyOf())
        if (removed > 0u) {
            context.getSharedPreferences(SECURE_PREFS, Context.MODE_PRIVATE).edit().clear().apply()
            runCatching {
                val ks = secureKeyStore()
                listOf("AES/GCM/NoPadding:$SERVICE", "AES/GCM/NoPadding:$SERVICE:keystoreUnauthenticated").forEach { if (ks.containsAlias(it)) ks.deleteEntry(it) }
            }
            Log.i(TAG, "rn data removed ($removed files)")
        }
        flags(context).edit().remove(IMPORTED_AT).apply()
    }
}
