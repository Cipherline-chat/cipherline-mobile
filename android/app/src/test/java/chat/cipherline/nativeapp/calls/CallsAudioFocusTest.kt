package chat.cipherline.nativeapp.calls

import android.media.AudioManager
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** android-calls-3 (#6): losing audio focus mutes the mic, except while sharing screen audio (it rides the mic track) and no phone call is on. */
class CallsAudioFocusTest {
    @Test fun `normal call mutes on any focus loss`() {
        assertTrue(CallOs.muteOnFocusLoss(false, AudioManager.MODE_IN_COMMUNICATION))
        assertTrue(CallOs.muteOnFocusLoss(false, AudioManager.MODE_NORMAL))
    }
    @Test fun `sharing audio keeps the mic live when another app takes focus`() {
        assertFalse(CallOs.muteOnFocusLoss(true, AudioManager.MODE_IN_COMMUNICATION))
        assertFalse(CallOs.muteOnFocusLoss(true, AudioManager.MODE_NORMAL))
    }
    @Test fun `a real phone call still mutes while sharing`() {
        assertTrue(CallOs.muteOnFocusLoss(true, AudioManager.MODE_IN_CALL))
        assertTrue(CallOs.muteOnFocusLoss(true, AudioManager.MODE_RINGTONE))
    }
}
