package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import uniffi.cl_ffi.CategoryFfi
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.ServerLayoutFfi

class ChannelPickerTest {
    private fun ch(id: String, name: String, cat: String?, kind: String = "text") =
        ChannelFfi(id, "s", kind, name, null, cat, null, null, 0u, 0u, 0u, 0u, false, 0uL)
    private fun cat(id: String, name: String, parent: String? = null) = CategoryFfi(id, name, null, "text", parent, null, null, null, "#ffc94d")

    private val layout = ServerLayoutFfi(
        categories = listOf(cat("a", "Alpha"), cat("b", "Beta"), cat("a1", "Deep", parent = "a")),
        channels = listOf(ch("1", "general", null), ch("2", "rules", "a"), ch("3", "art", "a1"), ch("4", "voice", "a", kind = "voice"),
            ch("5", "beta-chat", "b"), ch("6", "lost", "gone")),
    )

    @Test fun groupsFollowTheChannelListOrderWithSubcategoriesUnderTheirParent() {
        val g = channelPickGroups(layout) { it.kind == "text" }
        assertEquals(listOf(null, "Alpha", "Alpha › Deep", "Beta"), g.map { it.label })
        // An unknown category id falls back to the top group instead of vanishing; voice channels are filtered out.
        assertEquals(listOf("general", "lost"), g[0].channels.map { it.name })
        assertEquals(listOf("rules"), g[1].channels.map { it.name })
    }

    @Test fun searchMatchesNamesIgnoringCaseAndAHashAndKeepsAMatchingCategoryWhole() {
        val g = channelPickGroups(layout) { it.kind == "text" }
        assertEquals(listOf("art"), filterChannelPickGroups(g, " #ART ").flatMap { it.channels }.map { it.name })
        assertEquals(listOf("beta-chat"), filterChannelPickGroups(g, "beta").flatMap { it.channels }.map { it.name })
        assertEquals(0, filterChannelPickGroups(g, "zzz").size)
        assertEquals(g, filterChannelPickGroups(g, "  "))
    }

    @Test fun fiveHundredChannelsGroupAndFilterQuickly() {
        val cats = (0 until 12).map { cat("c$it", "Cat $it") }
        val chans = (0 until 528).map { ch("x$it", "chan-$it", "c${it % 12}") }
        val big = ServerLayoutFfi(cats, chans)
        val t0 = System.nanoTime()
        repeat(20) { filterChannelPickGroups(channelPickGroups(big) { true }, "chan-4") }
        val perRunMs = (System.nanoTime() - t0) / 20 / 1_000_000.0
        assertEquals(528, channelPickGroups(big) { true }.sumOf { it.channels.size })
        kotlin.test.assertTrue(perRunMs < 50.0, "group + filter of 528 channels took $perRunMs ms")
    }
}
