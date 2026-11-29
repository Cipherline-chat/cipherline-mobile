package chat.cipherline.nativeapp.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color as AColor
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.Typeface
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel

/**
 * The profile share card (desktop `utils/shareCard.ts`, `ProfileShareDialog.tsx`): banner, avatar, name#tag and a QR code for
 * your invite link, drawn on this device (360 x 588 design units, rendered at 2x). Same geometry and colours; the QR uses error
 * correction M with a 3-module quiet zone on a near-white plate, rounded modules and rounded finder patterns.
 */
object ShareCard {
    const val W = 360f
    const val H = 588f
    private val NAVY = 0xFF131A30.toInt(); private val ABYSS = 0xFF0B0F1E.toInt(); private val TEXT = 0xFFF4F7FF.toInt()
    private val MUTED = 0xFFA7B3D4.toInt(); private val FAINT = 0xFF5E6B8F.toInt(); private val LUME = 0xFF25E0C8.toInt(); private val PLATE = 0xFFF4F7FF.toInt()

    fun linkFor(code: String?): Pair<String, String> =
        if (code != null && Regex("^[A-Za-z0-9-]{4,32}$").matches(code)) "https://cipherline.chat/ref/$code" to "cipherline.chat/ref/$code" else "https://cipherline.chat" to "cipherline.chat"

    private fun mix(a: Int, b: Int, t: Float): Int = AColor.rgb(
        (AColor.red(a) + (AColor.red(b) - AColor.red(a)) * t).toInt(), (AColor.green(a) + (AColor.green(b) - AColor.green(a)) * t).toInt(), (AColor.blue(a) + (AColor.blue(b) - AColor.blue(a)) * t).toInt())

    private fun paint(c: Int, style: Paint.Style = Paint.Style.FILL, sw: Float = 0f) = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = c; this.style = style; strokeWidth = sw }
    private fun text(c: Int, size: Float, bold: Boolean, mono: Boolean = false, align: Paint.Align = Paint.Align.CENTER) = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = c; textSize = size; textAlign = align
        typeface = if (mono) Typeface.MONOSPACE else Typeface.create(Typeface.SANS_SERIF, if (bold) Typeface.BOLD else Typeface.NORMAL)
    }
    private fun fit(p: Paint, s: String, max: Float): String {
        if (p.measureText(s) <= max) return s
        var t = s; while (t.length > 1 && p.measureText("$t…") > max) t = t.dropLast(1); return "$t…"
    }
    private fun rr(c: Canvas, x: Float, y: Float, w: Float, h: Float, r: Float, p: Paint) = c.drawRoundRect(RectF(x, y, x + w, y + h), r, r, p)
    private fun cover(c: Canvas, img: Bitmap, x: Float, y: Float, w: Float, h: Float) {
        val s = maxOf(w / img.width, h / img.height); val sw = w / s; val sh = h / s
        val src = android.graphics.Rect(((img.width - sw) / 2).toInt(), ((img.height - sh) / 2).toInt(), ((img.width + sw) / 2).toInt(), ((img.height + sh) / 2).toInt())
        c.drawBitmap(img, src, RectF(x, y, x + w, y + h), Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG))
    }

    fun render(name: String, tag: String?, url: String, urlLabel: String, primary: Int?, accent: Int?, avatar: Bitmap?, banner: Bitmap?, scale: Float = 2f): Bitmap {
        val bmp = Bitmap.createBitmap((W * scale).toInt(), (H * scale).toInt(), Bitmap.Config.ARGB_8888)
        val c = Canvas(bmp); c.scale(scale, scale)
        val from = if (primary != null) mix(NAVY, primary, 0.18f) else NAVY
        val to = if (accent != null) mix(NAVY, accent, 0.18f) else NAVY
        // Body (clipped to the rounded card), banner, fade.
        c.save(); val clip = Path().apply { addRoundRect(RectF(0f, 0f, W, H), 26f, 26f, Path.Direction.CW) }; c.clipPath(clip)
        c.drawRect(0f, 0f, W, H, Paint().apply { shader = LinearGradient(0f, 0f, W * 0.4f, H, from, to, Shader.TileMode.CLAMP) })
        val bh = 132f
        if (banner != null) cover(c, banner, 0f, 0f, W, bh) else c.drawRect(0f, 0f, W, bh, paint(ABYSS))
        c.drawRect(0f, bh - 56f, W, bh, Paint().apply { shader = LinearGradient(0f, bh - 56f, 0f, bh, AColor.TRANSPARENT, from, Shader.TileMode.CLAMP) })
        c.restore()
        // Frame: the theme's true colours, else a hairline.
        if (primary != null && accent != null) rr(c, 1f, 1f, W - 2, H - 2, 25f, Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeWidth = 2f; shader = LinearGradient(0f, 0f, W, H, primary, accent, Shader.TileMode.CLAMP) })
        else rr(c, 1f, 1f, W - 2, H - 2, 25f, paint(0x1AFFFFFF, Paint.Style.STROKE, 1f))
        // Avatar with a ring of the body colour.
        val av = 96f; val ax = W / 2; val ay = bh
        c.drawCircle(ax, ay, av / 2 + 6, paint(from))
        c.save(); c.clipPath(Path().apply { addCircle(ax, ay, av / 2, Path.Direction.CW) })
        if (avatar != null) cover(c, avatar, ax - av / 2, ay - av / 2, av, av) else {
            c.drawRect(ax - av / 2, ay - av / 2, ax + av / 2, ay + av / 2, paint(0xFF243056.toInt()))
            val p = text(TEXT, 40f, true); c.drawText(name.take(1).uppercase().ifEmpty { "?" }, ax, ay + 14f, p)
        }
        c.restore()
        // Name #tag.
        val np = text(TEXT, 26f, true, align = Paint.Align.LEFT); val tp = text(MUTED, 14f, false, mono = true, align = Paint.Align.LEFT)
        val nm = fit(np, name, W - 64); val tg = tag?.let { "#$it" } ?: ""
        val tagW = if (tg.isNotEmpty()) tp.measureText(tg) + 8 else 0f; val nameW = np.measureText(nm); val nx = W / 2 - (nameW + tagW) / 2
        c.drawText(nm, nx, 230f, np); if (tg.isNotEmpty()) c.drawText(tg, nx + nameW + 8, 230f, tp)
        // QR plate.
        val ps = 196f; val px = (W - ps) / 2; val py = 254f
        rr(c, px, py, ps, ps, 18f, paint(PLATE))
        val m = QRCodeWriter().encode(url, BarcodeFormat.QR_CODE, 0, 0, mapOf(EncodeHintType.ERROR_CORRECTION to ErrorCorrectionLevel.M, EncodeHintType.MARGIN to 0))
        val n = m.width; val quiet = 3; val cell = (ps - 8) / (n + quiet * 2); val ox = px + 4 + quiet * cell; val oy = py + 4 + quiet * cell
        val ink = paint(ABYSS)
        fun inFinder(r: Int, col: Int) = (r < 7 && col < 7) || (r < 7 && col >= n - 7) || (r >= n - 7 && col < 7)
        for (r in 0 until n) for (col in 0 until n) { if (!m[col, r] || inFinder(r, col)) continue; rr(c, ox + col * cell + .35f, oy + r * cell + .35f, cell - .7f, cell - .7f, cell * .32f, ink) }
        for ((r, col) in listOf(0 to 0, 0 to n - 7, n - 7 to 0)) {
            val x = ox + col * cell; val y = oy + r * cell
            rr(c, x, y, cell * 7, cell * 7, cell * 2, ink); rr(c, x + cell, y + cell, cell * 5, cell * 5, cell * 1.4f, paint(PLATE)); rr(c, x + cell * 2, y + cell * 2, cell * 3, cell * 3, cell, ink)
        }
        // Caption + footer.
        c.drawText("Scan to join me on Cipherline", W / 2, py + ps + 30, text(TEXT, 15f, true))
        val lp = text(LUME, 12.5f, false, mono = true); c.drawText(fit(lp, urlLabel, W - 48), W / 2, py + ps + 52, lp)
        val fp = text(MUTED, 12.5f, true); c.drawText(fit(fp, "Already on Cipherline? Add $name$tg", W - 48), W / 2, H - 48, fp)
        c.drawText("End-to-end encrypted messages and calls", W / 2, H - 26, text(FAINT, 11.5f, true))
        return bmp
    }
}
