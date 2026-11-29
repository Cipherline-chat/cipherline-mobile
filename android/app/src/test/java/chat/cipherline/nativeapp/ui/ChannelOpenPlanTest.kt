package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Test

class ChannelOpenPlanTest {
    private fun p(from: String? = null, to: String = "c2", conv: Boolean = false, settings: Boolean = false, link: Boolean = false, sel: String? = "A", target: String = "B") =
        ChannelOpenPlan.plan(from, to, conv, settings, link, sel, target)

    @Test fun `notification for another server selects it and brings the Servers tab up`() =
        assertEquals(ChannelOpenPlan.Plan(false, true, true), p())
    @Test fun `notification for the selected server changes nothing underneath`() =
        assertEquals(ChannelOpenPlan.Plan(false, false, false), p(sel = "B"))
    @Test fun `no selection yet counts as different`() =
        assertEquals(ChannelOpenPlan.Plan(false, true, true), p(sel = null))
    @Test fun `a banner over an open channel still stacks`() =
        assertEquals(ChannelOpenPlan.Plan(true, false, false), p(from = "c1"))
    @Test fun `a link over an open channel replaces it and selects the linked server`() =
        assertEquals(ChannelOpenPlan.Plan(false, true, true), p(from = "c1", link = true, sel = "B"))
    @Test fun `a link to another server from a DM selects it`() =
        assertEquals(ChannelOpenPlan.Plan(false, true, true), p(conv = true, link = true))
    @Test fun `the same channel does not stack`() =
        assertEquals(ChannelOpenPlan.Plan(false, false, false), p(from = "c2", sel = "B"))
    @Test fun `settings open does not stack`() =
        assertEquals(ChannelOpenPlan.Plan(false, true, true), p(from = "c1", settings = true))
}
