package chat.cipherline.nativeapp.core

import org.junit.Assert.assertEquals
import org.junit.Test

/** The thumbnail size buckets the core serves (128 / 256 / 384 / 512 / 768 / 1024): a request rounds UP, past the top it clamps. */
class ThumbsTest {
    @Test fun roundsUpToTheNextBucket() {
        assertEquals(128, Thumbs.bucket(1)); assertEquals(128, Thumbs.bucket(128)); assertEquals(256, Thumbs.bucket(129))
        assertEquals(384, Thumbs.bucket(320)); assertEquals(512, Thumbs.bucket(385)); assertEquals(768, Thumbs.bucket(513)); assertEquals(1024, Thumbs.bucket(769))
    }
    @Test fun clampsAtTheTop() { assertEquals(1024, Thumbs.bucket(1025)); assertEquals(1024, Thumbs.bucket(100_000)) }
    @Test fun anInlinePictureAskedAtItsDisplaySize() { assertEquals(840, Thumbs.inlinePx(2.625f)); assertEquals(1024, Thumbs.bucket(Thumbs.inlinePx(2.625f))) }
}
