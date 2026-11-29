package chat.cipherline.nativeapp.ui

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.os.Build
import java.io.File

/**
 * What a picture or video looks like on the wire (photo-orient). Every staged file passes through [prepare] on a worker thread before it is encrypted:
 *  - JPEG / PNG / WebP / GIF / MP4 / MOV: the core rewrites it in place (`preparePhotoForSend`: EXIF rotation baked in, metadata and GPS removed; video location atoms freed;
 *    animated WebP / GIF stay animated). The core finds the type from the file's BYTES, not from [mime] or the name: an extensionless JPEG is cleaned like any other.
 *  - HEIC / HEIF / AVIF / TIFF / DNG and other formats the core cannot clean (the core answers `needs_transcode`): transcoded to JPEG with `ImageDecoder` (which applies
 *    the rotation), written with NO metadata. A JPEG also opens on desktop. The file name gets `.jpg` and the mime `image/jpeg`.
 * FAIL CLOSED (security audit A9): when the core cannot clean the file, or the transcode fails, [prepare] deletes the staged copy and throws [Refused]; the caller shows its
 * message and sends nothing. The original is never sent.
 */
object UploadPrep {
    class Result(val file: File, val name: String, val mime: String)

    /** The send is refused: [message] is shown to the user as it is. */
    class Refused(message: String) : Exception(message)

    fun refusal(name: String) = "Couldn’t remove the location from $name, so it wasn’t sent."

    /** True for the still formats the core cannot clean in place and that are transcoded to JPEG instead. */
    fun needsTranscode(mime: String): Boolean = mime.lowercase().let { it == "image/heic" || it == "image/heif" || it == "image/heic-sequence" || it == "image/heif-sequence" }

    /** `IMG_1.heic` -> `IMG_1.jpg`; a name without an extension just gains one. */
    fun jpegName(name: String): String {
        val dot = name.lastIndexOf('.')
        return (if (dot > 0) name.substring(0, dot) else name.ifBlank { "photo" }) + ".jpg"
    }

    /** Pictures longer than this many pixels are decoded at half size (a 100 MP HEIC would need 400 MB). */
    const val MAX_FULL_PIXELS = 48_000_000L

    /** The core's verdict for [path]: "stripped", "rotated", ... or "needs_transcode"; null when it refused (a throw). Replaced in tests. */
    internal var clean: (path: String, mime: String) -> String? = { p, m -> try { uniffi.cl_ffi.preparePhotoForSend(p, m) } catch (_: Throwable) { null } }

    /** Pure decision: what to do with the core's answer. */
    internal fun verdict(answer: String?): Step = when (answer) {
        null -> Step.Refuse
        "needs_transcode" -> Step.Transcode
        else -> Step.Done
    }
    internal enum class Step { Done, Transcode, Refuse }

    /** Clean [file] (an app-private copy) for sending. Runs blocking work: call it off the main thread. Throws [Refused] (and removes [file]) when it cannot be made safe. */
    fun prepare(file: File, name: String, mime: String): Result {
        var f = file; var n = name; var m = mime
        try {
            val first = verdict(clean(f.absolutePath, m))
            if (first == Step.Refuse) throw Refused(refusal(n))
            if (first == Step.Transcode) {
                val t = try { transcode(f, n) } catch (e: Throwable) { throw Refused(refusal(n)) }
                f = t.file; n = t.name; m = t.mime
                // Whatever the decoder wrote goes through the core cleaner too, and must come back as a clean JPEG.
                if (verdict(clean(f.absolutePath, m)) != Step.Done) throw Refused(refusal(n))
            }
        } catch (e: Throwable) {
            runCatching { f.delete() }; runCatching { file.delete() }
            throw if (e is Refused) e else Refused(refusal(n))
        }
        return Result(f, n, m)
    }

    /** HEIC / HEIF -> JPEG (q92, upright, no metadata). Throws when it cannot (the caller must not send the original). */
    fun transcode(file: File, name: String): Result {
        if (Build.VERSION.SDK_INT < 28) error("This photo format needs Android 9 or newer.")
        val out = File(file.parentFile, file.name + ".jpg")
        val bmp = ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { dec, info, _ ->
            dec.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            if (info.size.width.toLong() * info.size.height > MAX_FULL_PIXELS) dec.setTargetSampleSize(2)
        }
        try {
            val ok = out.outputStream().use { bmp.compress(Bitmap.CompressFormat.JPEG, 92, it) }
            if (!ok || out.length() == 0L) error("Couldn’t convert the photo.")
        } finally { bmp.recycle() }
        file.delete()
        return Result(out, jpegName(name), "image/jpeg")
    }
}
