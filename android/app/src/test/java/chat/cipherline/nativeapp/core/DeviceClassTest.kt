package chat.cipherline.nativeapp.core

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DeviceClassTest {
    @Test fun androidGoIsLowEnd() = assertTrue(DeviceClass.decide(true, 8000, 512, 8))
    @Test fun threeGigPhoneIsLowEnd() = assertTrue(DeviceClass.decide(false, 2900, 256, 8))
    @Test fun smallHeapIsLowEnd() = assertTrue(DeviceClass.decide(false, 6000, 128, 8))
    @Test fun fourCoresAndModestRamIsLowEnd() = assertTrue(DeviceClass.decide(false, 3800, 256, 4))
    @Test fun fourGigEightCoreIsNormal() = assertFalse(DeviceClass.decide(false, 3700, 256, 8))
    @Test fun flagshipIsNormal() = assertFalse(DeviceClass.decide(false, 11500, 512, 8))
    @Test fun fourCoreTabletWithPlentyOfRamIsNormal() = assertFalse(DeviceClass.decide(false, 7800, 384, 4))
    @Test fun unknownValuesDoNotMakeALowEndPhone() = assertFalse(DeviceClass.decide(false, 0, 0, 0))
    @Test fun boundaryRamIsNormal() = assertFalse(DeviceClass.decide(false, DeviceClass.LOW_RAM_MB, 256, 8))
}
