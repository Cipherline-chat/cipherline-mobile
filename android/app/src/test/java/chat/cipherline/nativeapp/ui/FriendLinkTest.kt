package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Test

/** qr-friend-lookup: the by-link reply decides between "open this profile" and one gentle no-match line. */
class FriendLinkTest {
    @Test fun `a 200 reply opens that user's profile`() {
        assertEquals(FriendLink.Outcome.Open("u-1", false), FriendLink.outcome("""{"user_id":"u-1","username":"mia","discriminator":42,"is_self":false}"""))
    }
    @Test fun `your own code opens your own profile`() {
        assertEquals(FriendLink.Outcome.Open("me", true), FriendLink.outcome("""{"user_id":"me","username":"x","discriminator":null,"is_self":true}"""))
    }
    @Test fun `a missing is_self reads as someone else`() {
        assertEquals(FriendLink.Outcome.Open("u-2", false), FriendLink.outcome("""{"user_id":"u-2","username":"x"}"""))
    }
    @Test fun `a failed call, junk, an empty object or a blank id are all no match`() {
        for (r in listOf(null, "", "not json", "[]", "{}", """{"user_id":""}""", """{"user_id":null}""", """{"statusCode":404,"message":"Not Found"}"""))
            assertEquals(r.toString(), FriendLink.Outcome.NoMatch, FriendLink.outcome(r))
    }
}
