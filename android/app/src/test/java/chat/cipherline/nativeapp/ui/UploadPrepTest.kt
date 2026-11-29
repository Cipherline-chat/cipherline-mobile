package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** photo-orient: which formats are transcoded (HEIC / HEIF) and what the result is called. The ImageDecoder half runs on the emulator. */
class UploadPrepTest {
    @Test fun heicAndHeifAreTranscodedEverythingElseIsCleanedInPlace() {
        for (m in listOf("image/heic", "image/HEIF", "image/heic-sequence", "image/heif-sequence")) assertTrue(UploadPrep.needsTranscode(m), m)
        for (m in listOf("image/jpeg", "image/png", "image/webp", "image/gif", "video/mp4", "application/pdf", "")) assertFalse(UploadPrep.needsTranscode(m), m)
    }

    @Test fun jpegNameReplacesTheExtension() {
        assertEquals("IMG_0001.jpg", UploadPrep.jpegName("IMG_0001.HEIC"))
        assertEquals("a.b.jpg", UploadPrep.jpegName("a.b.heif"))
        assertEquals("photo.jpg", UploadPrep.jpegName(""))
        assertEquals("noext.jpg", UploadPrep.jpegName("noext"))
        assertEquals(".hidden.jpg", UploadPrep.jpegName(".hidden"))
    }

    // ---- A9: fail closed ----

    private fun tmp(): java.io.File = java.io.File.createTempFile("upload-prep", ".bin").apply { writeText("x") }

    @Test fun theCoresAnswerDecidesNotTheMime() {
        assertEquals(UploadPrep.Step.Refuse, UploadPrep.verdict(null))
        assertEquals(UploadPrep.Step.Transcode, UploadPrep.verdict("needs_transcode"))
        for (a in listOf("stripped", "rotated", "orientation_kept", "untouched")) assertEquals(UploadPrep.Step.Done, UploadPrep.verdict(a))
    }

    @Test fun aCoreFailureRefusesTheSendAndDeletesTheCopy() {
        val real = UploadPrep.clean
        try {
            UploadPrep.clean = { _, _ -> null }
            val f = tmp()
            val e = runCatching { UploadPrep.prepare(f, "IMG_1", "application/octet-stream") }.exceptionOrNull()
            assertTrue(e is UploadPrep.Refused, "must refuse, not send the original")
            assertTrue(e!!.message!!.contains("IMG_1"))
            assertFalse(f.exists(), "the plaintext staged copy is removed")
        } finally { UploadPrep.clean = real }
    }

    @Test fun aFormatOnlyTheDecoderCanCleanThatFailsToTranscodeIsRefused() {
        val real = UploadPrep.clean
        try {
            UploadPrep.clean = { _, _ -> "needs_transcode" }
            val f = tmp()
            // Host JVM: android.os.Build.VERSION.SDK_INT is 0 here (or the stub throws), so the transcode fails exactly like an undecodable photo does on a phone.
            val e = runCatching { UploadPrep.prepare(f, "shot.tiff", "image/tiff") }.exceptionOrNull()
            assertTrue(e is UploadPrep.Refused)
            assertFalse(f.exists())
        } finally { UploadPrep.clean = real }
    }

    @Test fun aCleanedFileIsReturnedAsIs() {
        val real = UploadPrep.clean
        try {
            UploadPrep.clean = { _, _ -> "stripped" }
            val f = tmp()
            val r = UploadPrep.prepare(f, "a.jpg", "image/jpeg")
            assertEquals(f, r.file); assertEquals("image/jpeg", r.mime); assertTrue(f.exists())
        } finally { UploadPrep.clean = real }
    }
}
