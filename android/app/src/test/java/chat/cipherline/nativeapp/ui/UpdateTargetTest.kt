package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdateTargetTest {
    @Test fun aPlayInstallUpdatesThroughPlayWithTheWebListingAsFallback() {
        assertEquals(
            listOf("market://details?id=chat.cipherline.app", "https://play.google.com/store/apps/details?id=chat.cipherline.app"),
            UpdateTarget.primary("com.android.vending"),
        )
        assertTrue(UpdateTarget.fromPlay("com.android.vending"))
    }

    @Test fun aSideloadedInstallKeepsTheWebsiteDownload() {
        for (installer in listOf(null, "", "com.google.android.packageinstaller", "com.android.shell", "org.fdroid.fdroid")) {
            assertFalse("$installer", UpdateTarget.fromPlay(installer))
            assertEquals(listOf("https://cipherline.chat/download"), UpdateTarget.primary(installer))
        }
    }

    @Test fun aSideloadFollowsTheServersUpdateUrlWhenThereIsOne() {
        assertEquals(listOf("https://cipherline.chat/get/android"), UpdateTarget.primary(null, "https://cipherline.chat/get/android"))
    }
}
