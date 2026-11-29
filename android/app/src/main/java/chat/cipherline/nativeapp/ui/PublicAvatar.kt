package chat.cipherline.nativeapp.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/**
 * The public profile picture — desktop `utils/publicAvatar.ts` + `hooks/usePublicAvatarSync.ts`. The ONE profile image that
 * is not end-to-end encrypted (owner decision 2026-10-06): the same cropped avatar also goes up in plaintext to
 * `PUT /users/me/public-avatar`, where the server re-encodes it (256x256 WebP, metadata stripped) for the invite / referral
 * page. Only the image and the id of the encrypted avatar it was made from are sent. Always fail-soft: a problem here never
 * fails or slows an avatar change or app start.
 */
object PublicAvatar {
    private const val MAX_BYTES = 2 * 1024 * 1024
    private const val STILL_PX = 512
    private val done = HashSet<String>()

    private fun isPlain(b: ByteArray, png: Boolean = true) =
        (b.size >= 8 && b[0] == 0x89.toByte() && b[1] == 0x50.toByte() && b[2] == 0x4e.toByte() && b[3] == 0x47.toByte()) ||
            (b.size >= 3 && b[0] == 0xff.toByte() && b[1] == 0xd8.toByte() && b[2] == 0xff.toByte())

    /** The image to publish: a still PNG / JPEG as is (when it fits), else the first frame (<= 512 px) of an animated or oversized one. */
    fun still(bytes: ByteArray): ByteArray? {
        if (bytes.isEmpty()) return null
        if (isPlain(bytes) && bytes.size <= MAX_BYTES) return bytes
        val bmp = chat.cipherline.nativeapp.design.AnimatedMedia.firstFrame(bytes, STILL_PX)
            ?: chat.cipherline.nativeapp.core.ImageGuard.decode(bytes, 2048)?.let { b ->
                val m = maxOf(b.width, b.height)
                if (m > STILL_PX) android.graphics.Bitmap.createScaledBitmap(b, (b.width * STILL_PX / m).coerceAtLeast(1), (b.height * STILL_PX / m).coerceAtLeast(1), true) else b
            } ?: return null
        fun enc(fmt: android.graphics.Bitmap.CompressFormat, q: Int) = java.io.ByteArrayOutputStream().also { bmp.compress(fmt, q, it) }.toByteArray()
        val png = enc(android.graphics.Bitmap.CompressFormat.PNG, 100)
        return if (png.size <= MAX_BYTES) png else enc(android.graphics.Bitmap.CompressFormat.JPEG, 90).takeIf { it.size <= MAX_BYTES }
    }

    /** After an avatar change: publish the cropped image as the public copy of the encrypted avatar [attachmentId]. */
    suspend fun publish(attachmentId: String, bytes: ByteArray) = withContext(Dispatchers.Default) {
        val s = still(bytes) ?: return@withContext
        runCatching { Core.engine.publishPublicAvatar(attachmentId, s) }
    }

    /** Startup backfill / self-heal: one status read and at most one write per (account, avatar) per session. */
    suspend fun sync() = withContext(Dispatchers.IO) {
        val me = runCatching { apiObj("GET", "/auth/me") }.getOrNull() ?: return@withContext
        val avatar = me.optString("avatar_url").takeIf { it.isNotBlank() && it != "null" }
        val key = "${Core.engine.userId()}:${avatar ?: ""}"
        if (!done.add(key)) return@withContext
        val action = runCatching { Core.engine.publicAvatarSyncAction(avatar) }.getOrElse { done.remove(key); return@withContext }
        if (action == "upload" && avatar != null) {
            val b = runCatching { Core.engine.profileImage(avatar) }.getOrNull() ?: return@withContext
            publish(avatar, b)
        }
    }
}

/** Waits clear of the boot burst, then brings the public copy in line with the current avatar (desktop `usePublicAvatarSync`). */
@Composable
fun PublicAvatarSyncHost() {
    LaunchedEffect(Unit) { delay(20_000); runCatching { PublicAvatar.sync() } }
}
