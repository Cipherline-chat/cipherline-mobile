package chat.cipherline.nativeapp.core

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
import android.graphics.RectF
import androidx.core.content.FileProvider
import chat.cipherline.nativeapp.R
import java.io.File

/**
 * Bitmaps for banners: the sender's picture with the SERVER'S icon as a small badge at its bottom
 * left (a server banner; the system draws the app icon at the bottom right), the server icon's own fallback (the in-app one: the id's palette colour
 * with dark initials), and the attachment picture a banner can carry.
 */
internal object NotifArt {
    /** Decode `bytes` (animated GIF / WebP: the first frame) no larger than `max` px on a side. */
    fun decode(bytes: ByteArray, max: Int): Bitmap? = ImageGuard.decode(bytes, max)

    /** The server's rounded-square icon (the in-app fallback when it has no image or it is not cached yet). */
    fun serverTile(context: Context, serverId: String, name: String, image: Bitmap?, size: Int = 128): Bitmap {
        val out = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val c = Canvas(out)
        val p = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        val rect = RectF(0f, 0f, size.toFloat(), size.toFloat())
        val radius = size * 0.24f
        if (image != null) {
            c.drawRoundRect(rect, radius, radius, p)
            p.xfermode = PorterDuffXfermode(PorterDuff.Mode.SRC_IN)
            val side = minOf(image.width, image.height)
            val src = android.graphics.Rect((image.width - side) / 2, (image.height - side) / 2, (image.width + side) / 2, (image.height + side) / 2)
            c.drawBitmap(image, src, android.graphics.Rect(0, 0, size, size), p)
        } else {
            val col = chat.cipherline.nativeapp.design.avatarColor(serverId)
            p.color = android.graphics.Color.argb((col.alpha * 255).toInt(), (col.red * 255).toInt(), (col.green * 255).toInt(), (col.blue * 255).toInt())
            c.drawRoundRect(rect, radius, radius, p)
            p.color = 0xFF0B0F1E.toInt()
            p.textAlign = Paint.Align.CENTER
            p.textSize = size * 0.38f
            p.typeface = runCatching { androidx.core.content.res.ResourcesCompat.getFont(context, R.font.fredoka_semibold) }.getOrNull()
            val text = name.split(' ', '-', '_').filter { it.isNotBlank() }.take(2).joinToString("") { it.first().uppercase() }.ifBlank { "?" }
            c.drawText(text, size / 2f, size / 2f - (p.descent() + p.ascent()) / 2, p)
        }
        return out
    }

    /** Badge geometry inside a square of `size`: the icon box and the ring box behind it (the ring's corner radius is 0.3 of the icon's side). */
    internal data class BadgeGeo(val boxLeft: Float, val boxTop: Float, val side: Float, val ringPad: Float, val ringRadius: Float) {
        fun box() = RectF(boxLeft, boxTop, boxLeft + side, boxTop + side)
        fun ring() = RectF(boxLeft - ringPad, boxTop - ringPad, boxLeft + side + ringPad, boxTop + side + ringPad)
    }

    /**
     * Diameter 32 %, ring 3 %, centred on the circle's UPPER-LEFT diagonal so the whole painted badge (the ring's rounded corner
     * included) stays inside the circle the system crops pictures to. The system's own app-icon badge sits at the bottom right.
     */
    internal fun badgeGeo(size: Float): BadgeGeo {
        val d = size * 0.32f
        val ring = size * 0.03f
        val half = d / 2 + ring
        val r = d * 0.3f
        val extent = (half - r) * 1.4142135f + r // ring box centre to its painted corner, along the diagonal
        val centre = size / 2f - (size / 2f - extent) / 1.4142135f
        return BadgeGeo(centre - d / 2, centre - d / 2, d, ring, r)
    }

    /**
     * `person` (their picture, already round) with `badge` at the top left, inside the circle the
     * system crops conversation pictures to, ringed in the app's dark so it reads on any picture.
     */
    fun withBadge(person: Bitmap, badge: Bitmap, size: Int = 256): Bitmap {
        val out = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val c = Canvas(out)
        val p = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        c.drawBitmap(person, null, RectF(0f, 0f, size.toFloat(), size.toFloat()), p)
        val g = badgeGeo(size.toFloat())
        p.color = 0xFF0B0F1E.toInt()
        c.drawRoundRect(g.ring(), g.ringRadius, g.ringRadius, p)
        c.drawBitmap(badge, null, g.box(), p)
        return out
    }

    /** A decrypted attachment picture, as a content Uri System UI can read (a banner's MessagingStyle picture). */
    fun pictureUri(context: Context, messageId: String, bytes: ByteArray): android.net.Uri? = runCatching {
        val bmp = decode(bytes, 1024) ?: return null
        val dir = File(context.cacheDir, "shared").apply { mkdirs() }
        val f = File(dir, "notif-${messageId.take(36)}.png")
        f.outputStream().use { bmp.compress(Bitmap.CompressFormat.PNG, 90, it) }
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", f)
        context.grantUriPermission("com.android.systemui", uri, android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION)
        uri
    }.getOrNull()
}
