package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** security-2 P-06: a missing / zero / negative declared size must not bypass the large-file tap gate. */
class AttachmentGateTest {
    private val limit = 50L * 1024 * 1024

    @Test fun unknownSizesAreGated() {
        assertTrue(isGatedSize(0, limit))
        assertTrue(isGatedSize(-1, limit))
        assertTrue(isGatedSize(Long.MIN_VALUE, limit))
    }

    @Test fun largeFilesAreStillGatedAndNormalOnesAutoLoad() {
        assertTrue(isGatedSize(limit + 1, limit))
        assertFalse(isGatedSize(1, limit))
        assertFalse(isGatedSize(limit, limit))
        assertFalse(isGatedSize(3_000_000, limit))
    }
}
