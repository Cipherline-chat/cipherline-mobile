package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class ReportEmojiNoteTest {
    @Test fun aPersonalPictureOnThisDeviceSaysItIsSent() {
        assertEquals("Personal — this picture is sent with your report", reportEmojiNote("personal", "included", false))
    }
    @Test fun everyShortfallSaysOnlyTheNameIsSent() {
        for (s in listOf("not_on_device", "too_large", "over_limit", "anything-new")) {
            assertTrue(reportEmojiNote("personal", s, false).contains("only its name is sent"), s)
        }
    }
    @Test fun aChildSafetyReportSendsNoPictureWhateverTheState() {
        assertEquals("Personal — only its name is sent with this kind of report", reportEmojiNote("personal", "included", true))
    }
    @Test fun aServerOneIsCopiedByTheServer() {
        assertTrue(reportEmojiNote("server", "server", false).contains("Cipherline’s copy"))
    }
}
