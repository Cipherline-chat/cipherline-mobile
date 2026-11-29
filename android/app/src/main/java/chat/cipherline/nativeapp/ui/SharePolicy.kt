package chat.cipherline.nativeapp.ui

import android.content.Context
import android.net.Uri
import java.io.File

/**
 * What the system share sheet may hand us (security review L-4). `EXTRA_STREAM` used to go straight to the file copy: a hostile
 * app could name `file:///data/user/0/chat.cipherline.app/files/...` and the app, reading with its OWN uid, would stage (and, once
 * the person picked a chat and pressed Send, upload) its private data. Now: `content://` only, never this app's own FileProvider
 * authority (that would expose our private cache), and a read permission the sender actually granted.
 */
object SharePolicy {
    /** Pure rule on the URI's parts. */
    fun acceptable(scheme: String?, authority: String?, ownPackage: String): Boolean {
        if (!"content".equals(scheme, ignoreCase = true)) return false
        val a = authority?.lowercase() ?: return false
        if (a.isBlank()) return false
        // our own providers: "<package>.files" and anything else namespaced under the package
        val own = ownPackage.lowercase()
        if (a == own || a.startsWith("$own.")) return false
        // user-info or odd authorities ("evil@chat.cipherline.app.files") are not what they look like
        if (a.contains('@')) return false
        return true
    }

    /** True when [path] is inside one of [dirs] (compared on canonical paths, so `..` and symlinks cannot hide it). */
    fun insideAny(path: String, dirs: List<String>): Boolean {
        val p = runCatching { File(path).canonicalPath }.getOrDefault(path)
        return dirs.any { d -> val c = runCatching { File(d).canonicalPath }.getOrDefault(d); p == c || p.startsWith(c.trimEnd('/') + "/") }
    }

    /** The URI is fit to take, and the sender really granted us read access to it. */
    fun accept(context: Context, uri: Uri, intentGrantsRead: Boolean): Boolean {
        if (!acceptable(uri.scheme, uri.authority, context.packageName)) return false
        val granted = context.checkUriPermission(uri, android.os.Process.myPid(), android.os.Process.myUid(), android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION) == android.content.pm.PackageManager.PERMISSION_GRANTED
        return granted || intentGrantsRead
    }

    /**
     * Defence in depth at copy time: whatever the URI claims, the descriptor it opens must not be one of this app's own private files
     * (other than the cache staging areas the app itself writes: cache/camera shots, cache/shared pasted images and shared-out copies).
     */
    fun opensPrivateFile(context: Context, pfd: android.os.ParcelFileDescriptor, exemptStaging: Boolean = true): Boolean {
        val target = runCatching { java.nio.file.Files.readSymbolicLink(java.nio.file.Paths.get("/proc/self/fd/${pfd.fd}")).toString() }.getOrNull() ?: return false
        val own = listOfNotNull(context.dataDir.path, context.filesDir.parent)
        if (!insideAny(target, own)) return false
        // Security review A-02: only the two folders this app itself stages into are exempt (and only when asked: a file arriving from
        // ANOTHER app, such as a clipboard item, is checked with exemptStaging = false, so a private file can never pass because
        // it sits, or was copied, under cache/shared).
        return !exemptStaging || !insideAny(target, listOf(pastedDir(context).path, CameraCapture.dir(context.cacheDir).path))
    }

    /** `cache/shared/pasted`: the only part of `cache/shared` that is a staging area for sending (the rest is decrypted copies going OUT). */
    fun pastedDir(context: Context) = File(context.cacheDir, "shared/pasted")

    /** At most this many files per share / paste (the picker takes 10); the rest are counted as dropped. */
    const val MAX_URIS = 20
    /** Most bytes one share may copy into app storage in total (the Pro per-file limit). */
    const val MAX_TOTAL_BYTES = 2L * 1024 * 1024 * 1024
    /** A pasted picture: per image and per paste. */
    const val MAX_PASTE_BYTES = 25L * 1024 * 1024
    const val MAX_PASTE_TOTAL = 100L * 1024 * 1024
    const val MAX_PASTE_COUNT = 10

    /**
     * Copies [input] to [out], counting the REAL bytes and stopping the moment [cap] is passed (a provider's declared size is the
     * sender's claim; a stream can be endless). Returns the bytes copied, or -1 when the stream is longer than [cap], in which case
     * the caller deletes the partial output.
     */
    fun copyCapped(input: java.io.InputStream, out: java.io.OutputStream, cap: Long): Long {
        val buf = ByteArray(64 * 1024)
        var total = 0L
        while (true) {
            val n = input.read(buf)
            if (n < 0) return total
            total += n
            if (total > cap) return -1
            out.write(buf, 0, n)
        }
    }

    /** The first [limit] items, and how many were left out. */
    fun <T> capCount(items: List<T>, limit: Int = MAX_URIS): Pair<List<T>, Int> = items.take(limit) to (items.size - limit).coerceAtLeast(0)
}

/**
 * Decrypted media made for Share / Copy image (security review L-10): each copy gets an unguessable folder of its own
 * (`cache/shared/out/<uuid>/<name>`, so two files with the same name never collide), and old ones are deleted when the app
 * comes back to the foreground, when it goes to the background, and (for the slow receivers) a few minutes later; the whole
 * folder is also cleared at every process start (Core.open). Camera / paste staging files are NOT in this folder.
 */
object SharedCache {
    fun root(context: Context) = File(context.cacheDir, "shared/out")

    fun newFile(context: Context, filename: String): File {
        val dir = File(root(context), java.util.UUID.randomUUID().toString()).apply { mkdirs() }
        return File(dir, safeName(filename))
    }

    /** Delete share-out copies older than [olderThanMs] (0 = all) and decrypted notification pictures older than an hour. */
    fun sweep(context: Context, olderThanMs: Long, now: Long = System.currentTimeMillis()) {
        runCatching { root(context).listFiles()?.forEach { if (olderThanMs <= 0 || now - it.lastModified() >= olderThanMs) it.deleteRecursively() } }
        runCatching { File(context.cacheDir, "shared").listFiles { f -> f.name.startsWith("notif-") }?.forEach { if (now - it.lastModified() >= 3_600_000L) it.delete() } }
    }

    private val handler by lazy { android.os.Handler(android.os.Looper.getMainLooper()) }
    private var scheduled: Runnable? = null
    /** Backgrounded: nothing recent is still needed except by a slow receiver; sweep the old now and everything in 10 minutes. */
    fun onBackground(context: Context) {
        sweep(context, 5 * 60_000L)
        scheduled?.let { handler.removeCallbacks(it) }
        val app = context.applicationContext
        scheduled = Runnable { sweep(app, 0) }.also { handler.postDelayed(it, 10 * 60_000L) }
    }
    /** Back in the foreground: a share that was cancelled or finished leaves nothing behind (a copy younger than 30 s may still be being read). */
    fun onForeground(context: Context) { scheduled?.let { handler.removeCallbacks(it) }; scheduled = null; sweep(context, 30_000L) }
}
