package chat.cipherline.nativeapp.design

import chat.cipherline.nativeapp.design.ClStatusDotGeometry.Layer
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/**
 * status-parity: desktop's status shapes (utils/userStatusModel.ts `statusShape` / `statusDotFill`, 2f858c195) and their
 * solid backing disc (38dad3378). Mirrors desktop's statusShape.test.ts.
 */
class StatusShapeTest {
    private val all = listOf(ClPresence.Online, ClPresence.Away, ClPresence.Dnd, ClPresence.Offline)

    @Test fun eachStatusHasItsOwnShape() {
        assertEquals(listOf(ClStatusShape.Dot, ClStatusShape.Crescent, ClStatusShape.Minus, ClStatusShape.Ring), all.map(::clStatusShape))
        assertEquals(4, all.map(::clStatusShape).toSet().size)
    }

    @Test fun unknownStatusesAreTheOfflineRing() {
        // desktop normalizeStatus: anything unknown (incl. "invisible") renders offline
        assertEquals(ClStatusShape.Ring, clStatusShape(clPresenceOf("invisible")))
        assertEquals(ClStatusShape.Ring, clStatusShape(clPresenceOf(null)))
    }

    @Test fun geometryIsDesktopsGradientStops() {
        // ellipse 46% 46% at 72% 28%, transparent 0 94%, colour 100%: centre (72-50)% of D = 0.44 r; edge 0.97 * 0.46 D
        assertEquals((0.72f - 0.5f) * 2, ClStatusDotGeometry.BITE_DX, 1e-4f)
        assertEquals((0.28f - 0.5f) * 2, ClStatusDotGeometry.BITE_DY, 1e-4f)
        assertEquals(0.46f * 2 * (0.94f + 1f) / 2, ClStatusDotGeometry.BITE_R, 1e-3f)
        // circle closest-side, transparent 0 46%, colour 52%
        assertEquals((0.46f + 0.52f) / 2, ClStatusDotGeometry.RING_HOLE, 1e-4f)
        // 50% 50% / 64% 24%
        assertEquals(0.64f, ClStatusDotGeometry.MINUS_W); assertEquals(0.24f, ClStatusDotGeometry.MINUS_H)
    }

    @Test fun shapesAreDistinctInGreyscale() {
        // Sample a grid: no two shapes cover the same points (presence never relies on colour alone).
        val grids = ClStatusShape.entries.map { sh ->
            (0 until 21).flatMap { i -> (0 until 21).map { j -> ClStatusDotGeometry.layerAt(sh, i / 10f - 1, j / 10f - 1) } }
        }
        assertEquals(4, grids.toSet().size)
    }

    @Test fun cutOutsShowTheBackingNeverTheAvatar() {
        val g = ClStatusDotGeometry
        // idle: the top right is bitten out down to the backing; the bottom left is still colour
        assertEquals(Layer.Backing, g.layerAt(ClStatusShape.Crescent, 0.5f, -0.5f))
        assertEquals(Layer.Colour, g.layerAt(ClStatusShape.Crescent, -0.6f, 0.6f))
        // offline: hollow centre on the backing, colour at the rim
        assertEquals(Layer.Backing, g.layerAt(ClStatusShape.Ring, 0f, 0f))
        assertEquals(Layer.Colour, g.layerAt(ClStatusShape.Ring, 0.8f, 0f))
        // dnd: the bar is the dot-hole colour, the dot is opaque elsewhere (no backing layer at all)
        assertEquals(Layer.Hole, g.layerAt(ClStatusShape.Minus, 0f, 0f))
        assertEquals(Layer.Colour, g.layerAt(ClStatusShape.Minus, 0f, 0.5f))
        assertTrue((0 until 21).none { i -> g.layerAt(ClStatusShape.Minus, i / 10f - 1, 0.6f) == Layer.Backing })
        // online: a plain filled dot
        assertEquals(Layer.Colour, g.layerAt(ClStatusShape.Dot, 0.5f, -0.5f))
    }

    @Test fun crescentKeepsAVisibleHorn() {
        // a sanity bound: the crescent still covers a solid third of the dot (desktop's idle reads as a moon, not a sliver)
        var colour = 0; var inside = 0
        for (i in 0 until 101) for (j in 0 until 101) {
            val l = ClStatusDotGeometry.layerAt(ClStatusShape.Crescent, i / 50f - 1, j / 50f - 1)
            if (l != Layer.Outside) inside++
            if (l == Layer.Colour) colour++
        }
        val f = colour.toFloat() / inside
        assertTrue(f in 0.3f..0.6f, "crescent coverage $f")
    }

    @Test fun mobileGlyphIsDesktopsMobileStatusGlyph() {
        // MobileStatusGlyph.tsx: w = max(6, round(.8s)), h = max(9, round(1.3s)), r = max(2, round(.22s)),
        // inset = max(1, round(.14s)), chin = max(1, round(.16s)), screen radius = max(1, r - inset)
        assertEquals(ClMobileGlyphGeometry(8f, 13f, 2f, 1f, 2f, 1f), ClMobileGlyphGeometry.of(10f))
        assertEquals(ClMobileGlyphGeometry(10f, 16f, 3f, 2f, 2f, 1f), ClMobileGlyphGeometry.of(12f))
        assertEquals(ClMobileGlyphGeometry(6f, 10f, 2f, 1f, 1f, 1f), ClMobileGlyphGeometry.of(8f))
        assertEquals(ClMobileGlyphGeometry(13f, 21f, 4f, 2f, 3f, 2f), ClMobileGlyphGeometry.of(16f))
        // narrower than the dot and taller (a pill once the ring goes round it)
        for (s in listOf(8f, 10f, 12f, 16f)) { val g = ClMobileGlyphGeometry.of(s); assertTrue(g.w <= s && g.h > s) }
    }

    @Test fun noRingsStyleHidesHaloAndOfflineRing() {
        assertEquals(false, ClPresenceStyle.NoRings.halo); assertEquals(false, ClPresenceStyle.NoRings.showOffline)
        assertEquals(false, ClPresenceStyle.NoRings.decorations)
        // avatar-rings: the default (every list, row, picker, title bar) is ring-free; only profile previews opt into Ringed.
        assertEquals(ClPresenceStyle.NoRings, ClPresenceStyle.Default)
        assertEquals(true, ClPresenceStyle.Ringed.halo); assertEquals(true, ClPresenceStyle.Ringed.showOffline); assertEquals(true, ClPresenceStyle.Ringed.decorations)
    }
}
