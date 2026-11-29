package chat.cipherline.nativeapp.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Security review A-04: the inline Reply's conversation id travels in the PendingIntent's data, and only well-formed data is honoured. */
class ReplyRouteTest {
    @Test fun roundTripsIdsIncludingOddCharacters() {
        for (id in listOf("3f2c1a9e-aaaa-bbbb-cccc-1234567890ab", "channel:42/x y", "a+b%c", "é")) assertEquals(id, ReplyRoute.parse(ReplyRoute.build(id)))
    }

    @Test fun foreignOrMalformedDataIsRejected() {
        assertNull(ReplyRoute.parse(null))
        assertNull(ReplyRoute.parse(""))
        assertNull(ReplyRoute.parse("https://cipherline.chat/c/abc"))
        assertNull(ReplyRoute.parse("cipherline-reply://c/"))
        assertNull(ReplyRoute.parse("cipherline-reply://other/abc"))
        assertNull(ReplyRoute.parse("cipherline-reply://c/%ZZ"))
        assertNull(ReplyRoute.parse(ReplyRoute.build("x".repeat(500))))
    }
}
