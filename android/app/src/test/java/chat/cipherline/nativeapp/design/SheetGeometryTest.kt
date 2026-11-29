package chat.cipherline.nativeapp.design

import kotlin.test.Test
import kotlin.test.assertEquals

/** verify-fixes #6: how far below a focused field's top a sheet asks to reveal. */
class SheetGeometryTest {
    // field 56 px tall; viewport 300 px (the room above the keyboard on a 360x640 phone, scaled); 8 px padding.
    @Test fun wholeTailFitsRevealsThroughTheLineUnderTheButton() = assertEquals(238f + 8f, reachBottom(56f, 238f, 180f, 300f, 8f))
    @Test fun tailTooLongButPrimaryFitsRevealsThroughThePrimary() = assertEquals(180f + 8f, reachBottom(56f, 400f, 180f, 300f, 8f))
    @Test fun nothingFitsKeepsJustTheField() = assertEquals(56f, reachBottom(56f, 700f, 500f, 300f, 8f))
    @Test fun noPrimaryNoTailKeepsJustTheField() = assertEquals(56f, reachBottom(56f, null, null, 300f, 8f))
    @Test fun contentEndingAtTheFieldDoesNotShrinkTheSpan() = assertEquals(56f, reachBottom(56f, 56f, null, 300f, 8f))
    @Test fun exactFitCounts() = assertEquals(300f, reachBottom(56f, 292f, null, 300f, 8f))
}
