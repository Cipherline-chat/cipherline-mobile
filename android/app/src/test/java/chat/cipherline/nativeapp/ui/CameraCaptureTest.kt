package chat.cipherline.nativeapp.ui

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class CameraCaptureTest {
    private fun tmp(): File = java.nio.file.Files.createTempDirectory("camcap").toFile()

    @Test fun newFilesAreUniqueAndInTheCameraFolderNotShared() {
        val c = tmp()
        val a = CameraCapture.newFile(c, 1000); a.writeText("x")
        val b = CameraCapture.newFile(c, 1000)
        assertNotEquals(a, b)
        assertEquals(File(c, "camera"), a.parentFile)
        assertFalse(a.path.contains("/shared/"))
    }

    @Test fun resolveRejectsTraversalAndForeignNames() {
        val c = tmp()
        assertNull(CameraCapture.resolve(c, null))
        assertNull(CameraCapture.resolve(c, ""))
        assertNull(CameraCapture.resolve(c, "../shared/photo-1.jpg"))
        assertNull(CameraCapture.resolve(c, "secret.db"))
        assertEquals(File(c, "camera/photo-5.jpg"), CameraCapture.resolve(c, "photo-5.jpg"))
    }

    @Test fun acceptNeedsSuccessAndRealBytes() {
        val c = tmp()
        val f = CameraCapture.newFile(c)
        assertFalse(CameraCapture.accept(true, f))      // camera said yes but wrote nothing
        f.writeBytes(byteArrayOf(1, 2, 3))
        assertTrue(CameraCapture.accept(true, f))
        assertFalse(CameraCapture.accept(false, f))     // user backed out
        assertFalse(CameraCapture.accept(true, null))   // pending name lost
    }

    @Test fun sweepKeepsFreshShotsAndDropsStaleOnes() {
        val c = tmp()
        val old = CameraCapture.newFile(c, 1).apply { writeText("o"); setLastModified(1_000) }
        val fresh = CameraCapture.newFile(c, 2).apply { writeText("f"); setLastModified(10_000_000) }
        CameraCapture.sweep(c, now = 10_000_000 + 60_000)
        assertFalse(old.exists())
        assertTrue(fresh.exists())
    }
}
