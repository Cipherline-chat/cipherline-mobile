package chat.cipherline.nativeapp.design

import org.junit.Assert.assertFalse
import org.junit.Test

/** avatar-still: a profile picture is its still first frame by default; only profile views opt in. Twin: iOS AvatarStillRuleTests. */
class AvatarStillRuleTest {
    @Test fun avatarsAreStillByDefault() = assertFalse(avatarAnimatesByDefault())
}
