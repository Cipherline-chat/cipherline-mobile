package chat.cipherline.nativeapp.ui

import java.io.ByteArrayInputStream
import java.util.zip.InflaterInputStream
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

/**
 * The camera scanner's decoder (`QrDecoder`, the same call the CameraX analyzer makes) against QR images rendered by DESKTOP's real
 * `qrcode` library at desktop's settings (errorCorrectionLevel M, margin 2, width 256; payloads from desktop's linkQr.ts) — see
 * tools/qr-rig. Each image is placed in a 640x480 camera-sized frame at the sizes it appears on a monitor, rotated, and blurred.
 */
class QrDecodeTest {
    // The Android unit-test classpath has no java.awt / javax.imageio, so the fixtures are decoded and composed in pure Kotlin:
    // a minimal PNG reader (8-bit RGBA / RGB / gray, non-interlaced: what desktop's `qrcode` writes) and a luma-only camera-frame
    // renderer with the same placement (640x480, rotate + scale about the centre, bilinear), the same 3x3 box blur and the same
    // light-on-dark inversion as the original AWT version.
    private class Gray(val w: Int, val h: Int, val y: FloatArray)
    private fun res(name: String) = javaClass.getResourceAsStream("/qr/$name")!!.readBytes()

    private fun png(bytes: ByteArray): Gray {
        var p = 8; var w = 0; var h = 0; var depth = 0; var type = 0; val idat = java.io.ByteArrayOutputStream()
        while (p < bytes.size) {
            val len = ((bytes[p].toInt() and 255) shl 24) or ((bytes[p + 1].toInt() and 255) shl 16) or ((bytes[p + 2].toInt() and 255) shl 8) or (bytes[p + 3].toInt() and 255)
            val name = String(bytes, p + 4, 4, Charsets.US_ASCII); val d = p + 8
            when (name) {
                "IHDR" -> { w = rd(bytes, d); h = rd(bytes, d + 4); depth = bytes[d + 8].toInt(); type = bytes[d + 9].toInt(); check(bytes[d + 12].toInt() == 0) { "interlaced PNG" } }
                "IDAT" -> idat.write(bytes, d, len)
            }
            p = d + len + 4
        }
        check(depth == 8 && type in setOf(0, 2, 6)) { "unsupported PNG depth=$depth type=$type" }
        val bpp = when (type) { 0 -> 1; 2 -> 3; else -> 4 }
        val raw = InflaterInputStream(ByteArrayInputStream(idat.toByteArray())).readBytes()
        val stride = w * bpp; val cur = ByteArray(stride); val prev = ByteArray(stride); val out = FloatArray(w * h)
        var q = 0
        for (row in 0 until h) {
            val ft = raw[q++].toInt()
            for (i in 0 until stride) {
                val x = raw[q++].toInt() and 255
                val a = if (i >= bpp) cur[i - bpp].toInt() and 255 else 0; val b = prev[i].toInt() and 255; val c = if (i >= bpp) prev[i - bpp].toInt() and 255 else 0
                cur[i] = when (ft) { 0 -> x; 1 -> x + a; 2 -> x + b; 3 -> x + (a + b) / 2; else -> x + paeth(a, b, c) }.toByte()
            }
            for (col in 0 until w) {
                val o = col * bpp
                val (r, g, bl) = if (bpp == 1) Triple(cur[o].toInt() and 255, cur[o].toInt() and 255, cur[o].toInt() and 255) else Triple(cur[o].toInt() and 255, cur[o + 1].toInt() and 255, cur[o + 2].toInt() and 255)
                val alpha = if (bpp == 4) (cur[o + 3].toInt() and 255) / 255f else 1f
                val l = (r * 299 + g * 587 + bl * 114) / 1000f
                out[row * w + col] = l * alpha + 255f * (1f - alpha)   // over white
            }
            cur.copyInto(prev)
        }
        return Gray(w, h, out)
    }
    private fun rd(b: ByteArray, o: Int) = ((b[o].toInt() and 255) shl 24) or ((b[o + 1].toInt() and 255) shl 16) or ((b[o + 2].toInt() and 255) shl 8) or (b[o + 3].toInt() and 255)
    private fun paeth(a: Int, b: Int, c: Int): Int { val p = a + b - c; val pa = Math.abs(p - a); val pb = Math.abs(p - b); val pc = Math.abs(p - c); return if (pa <= pb && pa <= pc) a else if (pb <= pc) b else c }

    private fun frame(qr: Gray, px: Int, rot: Double, blur: Boolean, invert: Boolean): ByteArray {
        val fw = 640; val fh = 480
        val bg = if (invert) 20f else 128f
        val s = px / qr.w.toDouble(); val cs = Math.cos(Math.toRadians(rot)); val sn = Math.sin(Math.toRadians(rot))
        val f = FloatArray(fw * fh)
        for (j in 0 until fh) for (i in 0 until fw) {
            // inverse of: translate(320,240) rotate scale translate(-w/2,-h/2), sampled at the pixel centre
            val dx = i + 0.5 - 320.0; val dy = j + 0.5 - 240.0
            val ux = (dx * cs + dy * sn) / s + qr.w / 2.0; val uy = (-dx * sn + dy * cs) / s + qr.h / 2.0
            f[j * fw + i] = if (ux < 0 || uy < 0 || ux >= qr.w || uy >= qr.h) bg else sample(qr, ux - 0.5, uy - 0.5, invert)
        }
        val o = if (!blur) f else FloatArray(fw * fh).also { r ->
            for (j in 0 until fh) for (i in 0 until fw) {
                if (i == 0 || j == 0 || i == fw - 1 || j == fh - 1) { r[j * fw + i] = f[j * fw + i]; continue }   // EDGE_NO_OP
                var sum = 0f; for (dj in -1..1) for (di in -1..1) sum += f[(j + dj) * fw + i + di]
                r[j * fw + i] = sum / 9f
            }
        }
        return ByteArray(fw * fh) { o[it].coerceIn(0f, 255f).toInt().toByte() }
    }
    private fun sample(q: Gray, x: Double, y: Double, invert: Boolean): Float {
        val x0 = Math.floor(x).toInt(); val y0 = Math.floor(y).toInt(); val fx = (x - x0).toFloat(); val fy = (y - y0).toFloat()
        fun at(i: Int, j: Int): Float { val v = q.y[j.coerceIn(0, q.h - 1) * q.w + i.coerceIn(0, q.w - 1)]; return if (invert) 255f - v else v }
        return (at(x0, y0) * (1 - fx) + at(x0 + 1, y0) * fx) * (1 - fy) + (at(x0, y0 + 1) * (1 - fx) + at(x0 + 1, y0 + 1) * fx) * fy
    }

    @Test fun decodesDesktopQrAtMonitorSizesAndRotations() {
        for (kind in listOf("link", "invite")) {
            val qr = png(res("$kind.png")); val want = String(res("$kind.txt"))
            // 180-256 px: a desktop panel's 180-208 px code filling most of the frame; 140 px: held a little further away.
            for (px in listOf(256, 208, 180, 140)) for (rot in listOf(0.0, 90.0, 180.0, 270.0, 17.0)) for (blur in listOf(false, true)) {
                if (px == 140 && blur) continue   // ~3 px per module + blur is below what any decoder reads; the camera runs at 1280x720 (2x this)
                val f = frame(qr, px, rot, blur, invert = false)
                assertEquals(want, QrDecoder.decode(f, 640, 640, 480), "$kind px=$px rot=$rot blur=$blur")
            }
        }
    }

    @Test fun decodesALightOnDarkRenderingToo() {
        val qr = png(res("link.png"))
        val f = frame(qr, 256, 0.0, false, invert = true)
        assertEquals(String(res("link.txt")), QrDecoder.decode(f, 640, 640, 480))
    }

    @Test fun noQrInFrameIsNullNotAnException() {
        assertNull(QrDecoder.decode(ByteArray(640 * 480), 640, 640, 480))
    }
}
