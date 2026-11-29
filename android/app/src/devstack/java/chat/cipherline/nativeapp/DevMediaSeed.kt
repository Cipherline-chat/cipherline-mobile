package chat.cipherline.nativeapp

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import uniffi.cl_ffi.ClEngineInterface
import uniffi.cl_ffi.DevSeedPictureFfi
import java.io.ByteArrayOutputStream

/** DEV-STACK ONLY (src/devstack): the picture generator behind [DevHooks.seedMedia]. */
internal object DevMediaSeed {
    private const val DONE = "dev.media.seeded.v1"
    private val palette = intArrayOf(0xFF1ABC9C.toInt(), 0xFFE67E22.toInt(), 0xFF8E44AD.toInt(), 0xFF27AE60.toInt(), 0xFFE84393.toInt(), 0xFF2980B9.toInt(), 0xFFF1C40F.toInt(), 0xFFE74C3C.toInt())

    fun run(e: ClEngineInterface) {
        runCatching {
            if (e.setting(DONE) != "1") {
                val shapes = listOf(1600 to 1200, 1200 to 1600, 1200 to 1200, 2000 to 800, 900 to 1600, 1600 to 900)
                val pics = shapes.mapIndexed { i, (w, h) -> DevSeedPictureFfi(jpeg(photo(i, w, h), 85), "image/jpeg") } + DevSeedPictureFfi(png(transparent(900, 700)), "image/png")
                val users = listOf("demo-alice") + (0 until 16).map { "bulk-u$it" }
                val avatars = listOf(DevSeedPictureFfi(animatedGif(), "image/gif")) + (1 until 8).map { DevSeedPictureFfi(jpeg(avatar(it), 85), "image/jpeg") }
                e.devSeedMedia("demo-dm", pics, users, avatars, "", null)
                runCatching { e.setSetting(DONE, "1") }
            }
            // The server seed replaces the server row on each launch: the icon is stored again after it.
            e.devSeedMedia("demo-dm", emptyList(), emptyList(), emptyList(), "s1", DevSeedPictureFfi(jpeg(icon(), 85), "image/jpeg"))
        }
    }

    private fun jpeg(b: Bitmap, q: Int) = ByteArrayOutputStream().also { b.compress(Bitmap.CompressFormat.JPEG, q, it) }.toByteArray()
    private fun png(b: Bitmap) = ByteArrayOutputStream().also { b.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()

    private fun label(c: Canvas, text: String, w: Int, h: Int, size: Float) {
        val p = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE; textSize = size; textAlign = Paint.Align.CENTER; isFakeBoldText = true }
        c.drawText(text, w / 2f, h / 2f + size / 3f, p)
    }

    private fun photo(i: Int, w: Int, h: Int): Bitmap {
        val b = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888); val c = Canvas(b)
        c.drawPaint(Paint().apply { shader = LinearGradient(0f, 0f, w.toFloat(), h.toFloat(), palette[i % 8], palette[(i + 3) % 8], Shader.TileMode.CLAMP) })
        val ring = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.argb(30, 255, 255, 255) }
        for (k in 0 until 12) c.drawCircle(((k * 211) % w).toFloat(), ((k * 137) % h).toFloat(), (20 + (k * 37) % 160).toFloat(), ring)
        label(c, "Photo ${i + 1}  ${w}x$h", w, h, minOf(w, h) / 9f)
        return b
    }

    /** A bright disc and a ring on a FULLY TRANSPARENT background, plus a half-transparent band: a JPEG round trip would fill the clear parts black. */
    private fun transparent(w: Int, h: Int): Bitmap {
        val b = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888); val c = Canvas(b)
        c.drawCircle(w / 2f, h / 2f, h * 0.42f, Paint(Paint.ANTI_ALIAS_FLAG).apply { color = 0xFFF1C40F.toInt() })
        c.drawCircle(w / 2f, h / 2f, h * 0.30f, Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.TRANSPARENT; xfermode = android.graphics.PorterDuffXfermode(android.graphics.PorterDuff.Mode.CLEAR) })
        c.drawRect(0f, h * 0.45f, w.toFloat(), h * 0.55f, Paint().apply { color = Color.argb(110, 231, 76, 60) })
        return b
    }

    private fun avatar(i: Int): Bitmap {
        val b = Bitmap.createBitmap(512, 512, Bitmap.Config.ARGB_8888); val c = Canvas(b)
        c.drawColor(palette[i % 8]); c.drawCircle(256f, 220f, 160f, Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.argb(64, 255, 255, 255) })
        label(c, "A${i + 1}", 512, 512, 150f); return b
    }

    private fun icon(): Bitmap {
        val b = Bitmap.createBitmap(512, 512, Bitmap.Config.ARGB_8888); val c = Canvas(b)
        c.drawColor(0xFF3F51B5.toInt()); c.drawCircle(256f, 256f, 200f, Paint(Paint.ANTI_ALIAS_FLAG).apply { color = 0xFF1DE9B6.toInt() })
        label(c, "PS", 512, 512, 200f); return b
    }

    /** A 64x64, 4-frame animated GIF (a bar sweeping across), written by hand: Android has no GIF encoder. */
    private fun animatedGif(): ByteArray {
        val out = ByteArrayOutputStream(); val n = 64
        fun w16(v: Int) { out.write(v and 255); out.write(v shr 8 and 255) }
        out.write("GIF89a".toByteArray()); w16(n); w16(n); out.write(0xF1); out.write(0); out.write(0)   // global table, 4 colours
        for (c in intArrayOf(0x1A1A2E, 0x1ABC9C, 0xE67E22, 0xFFFFFF)) { out.write(c shr 16 and 255); out.write(c shr 8 and 255); out.write(c and 255) }
        out.write(0x21); out.write(0xFF); out.write(11); out.write("NETSCAPE2.0".toByteArray()); out.write(3); out.write(1); w16(0); out.write(0)   // loop forever
        for (f in 0 until 4) {
            out.write(0x21); out.write(0xF9); out.write(4); out.write(0); w16(25); out.write(0); out.write(0)   // 250 ms
            out.write(0x2C); w16(0); w16(0); w16(n); w16(n); out.write(0)
            val px = ByteArray(n * n) { i -> val x = i % n; val y = i / n; if (x in f * 16 until f * 16 + 16) (if (y % 2 == 0) 1 else 2).toByte() else 0 }
            out.write(2); val lzw = lzw(px, 2); var o = 0
            while (o < lzw.size) { val len = minOf(255, lzw.size - o); out.write(len); out.write(lzw, o, len); o += len }
            out.write(0)
        }
        out.write(0x3B); return out.toByteArray()
    }

    /** GIF LZW (variable code size 3..12 bits, clear code on a full table). */
    private fun lzw(data: ByteArray, minCode: Int): ByteArray {
        val clear = 1 shl minCode; val eoi = clear + 1
        val out = ByteArrayOutputStream(); var acc = 0; var bits = 0
        fun put(code: Int, size: Int) { acc = acc or (code shl bits); bits += size; while (bits >= 8) { out.write(acc and 255); acc = acc ushr 8; bits -= 8 } }
        var size = minCode + 1; var next = eoi + 1; val table = HashMap<Long, Int>()
        put(clear, size)
        var prefix = data[0].toInt() and 255
        for (i in 1 until data.size) {
            val k = data[i].toInt() and 255; val key = (prefix.toLong() shl 8) or k.toLong()
            val hit = table[key]
            if (hit != null) { prefix = hit; continue }
            put(prefix, size)
            if (next < 4096) { table[key] = next++; if (next - 1 == (1 shl size) && size < 12) size++ }
            else { put(clear, size); table.clear(); size = minCode + 1; next = eoi + 1 }
            prefix = k
        }
        put(prefix, size); put(eoi, size); if (bits > 0) out.write(acc and 255)
        return out.toByteArray()
    }
}
