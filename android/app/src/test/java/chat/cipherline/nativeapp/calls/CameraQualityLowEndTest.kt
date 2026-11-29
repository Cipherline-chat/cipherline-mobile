package chat.cipherline.nativeapp.calls

import org.junit.Assert.assertEquals
import org.junit.Test

class CameraQualityLowEndTest {
    private val all = CameraQuality.Caps(mapOf("1440p" to true, "1080p" to true, "720p" to true, "480p" to true), 1440, true, emptyMap())
    private val no720 = CameraQuality.Caps(mapOf("1440p" to false, "1080p" to false, "720p" to false, "480p" to true), 480, false, emptyMap())

    @Test fun autoOnANormalPhoneIsUnchanged() = assertEquals("1440p", CameraQuality.effective("auto", all))
    @Test fun autoOnALowEndPhoneIs720p() = assertEquals("720p", CameraQuality.effective("auto", all, lowEnd = true))
    @Test fun aPickedTierIsHonouredOnALowEndPhone() = assertEquals("1080p", CameraQuality.effective("1080p", all, lowEnd = true))
    @Test fun lowEndAutoStillStepsDownToWhatTheCameraDoes() = assertEquals("480p", CameraQuality.effective("auto", no720, lowEnd = true))
}
