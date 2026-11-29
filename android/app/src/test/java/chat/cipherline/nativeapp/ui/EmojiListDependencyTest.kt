package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class EmojiListDependencyTest {
    @Test fun plainTextDoesNotDependOnTheEmojiLists() {
        assertFalse(dependsOnEmojiLists("message 5: ok ok ok"))
        assertFalse(dependsOnEmojiLists("see https://example.com/page/5 for details"))
        assertFalse(dependsOnEmojiLists("Meet at 10:30, bring snacks"))
        assertFalse(dependsOnEmojiLists("a: b"))
        assertFalse(dependsOnEmojiLists(""))
    }
    @Test fun tokensAndShortcodesDo() {
        assertTrue(dependsOnEmojiLists("hi <@u:abc:Dawson>"))
        assertTrue(dependsOnEmojiLists("<:party:123> time"))
        assertTrue(dependsOnEmojiLists("look <#c1:general>"))
        assertTrue(dependsOnEmojiLists("nice :smile: one"))
        assertTrue(dependsOnEmojiLists("x :+1: y"))
        assertTrue(dependsOnEmojiLists("clock 10:30 and :wave:"))
    }
}
