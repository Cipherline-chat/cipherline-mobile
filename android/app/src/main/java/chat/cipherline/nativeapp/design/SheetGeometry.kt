package chat.cipherline.nativeapp.design

import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.boundsInRoot

/**
 * Where a sheet's pieces are, so a focused field can be brought into view TOGETHER with the sheet's primary button (verify-fixes #6).
 * Provided by [ClSheet]'s body, read by [keepVisibleWhenFocused] (fields) and [ClButton] (primary buttons). Outside a sheet the local is
 * null and everything behaves as before.
 *
 * The rule, pure in [reachBottom] (unit-tested): when a field takes focus, ask the enclosing scroll container to reveal the span from
 * the field's top down to
 *  1. the end of the sheet's content (the "or…" line under a button), if that span fits the viewport, else
 *  2. the primary button's bottom, if that fits, else
 *  3. just the field (and the primary button is pinned to the keyboard's edge, see [pinShift]).
 */
class SheetGeometry {
    var content: LayoutCoordinates? = null
    var viewport: LayoutCoordinates? = null
    private val primaries = LinkedHashMap<Any, LayoutCoordinates>()
    /** What the primary button says / does, so a pinned copy can be drawn (see [PinnedPrimary]). */
    class PrimaryInfo(val text: String, val onClick: () -> Unit, val enabled: Boolean, val loading: Boolean, val size: ClButtonSize, val icon: ClIconData?)
    private val infos = LinkedHashMap<Any, PrimaryInfo>()
    var pinnedKey by mutableStateOf<Any?>(null)
    var pinnedInfo by mutableStateOf<PrimaryInfo?>(null)
    var pinnedLeft by mutableFloatStateOf(0f)
    var pinnedWidth by mutableFloatStateOf(0f)
    /** Root-px bottom of the primary button that is lowest in the sheet (the one that gets pinned). */
    var pinnedNaturalBottom by mutableFloatStateOf(0f)
    /** How many fields in this sheet hold focus right now (0 or 1; a count survives focus hand-over order). */
    var focused by mutableIntStateOf(0)
    /** Bottom edge of the visible part of the sheet, in root pixels (the top of the keyboard when it is up). */
    var viewportBottom by mutableFloatStateOf(Float.MAX_VALUE)

    fun describe(key: Any, text: String?, onClick: () -> Unit, enabled: Boolean, loading: Boolean, size: ClButtonSize, icon: ClIconData?) {
        if (text == null) return
        val i = PrimaryInfo(text, onClick, enabled, loading, size, icon)
        infos[key] = i
        if (pinnedKey == null || pinnedKey == key) { pinnedKey = key; pinnedInfo = i }
    }
    fun forget(key: Any) {
        infos.remove(key); primaries.remove(key)
        if (pinnedKey == key) { pinnedKey = infos.keys.lastOrNull(); pinnedInfo = pinnedKey?.let { infos[it] } }
    }
    /** A primary button was laid out: remember where; the lowest one in the sheet is the pin candidate. */
    fun place(key: Any, c: LayoutCoordinates) {
        primaries[key] = c
        val low = primaries.entries.filter { it.value.isAttached }.maxByOrNull { it.value.boundsInRoot().bottom } ?: return
        val vp = viewport?.takeIf { it.isAttached }
        pinnedKey = low.key; pinnedInfo = infos[low.key]
        pinnedNaturalBottom = low.value.boundsInRoot().bottom
        val b = low.value.boundsInRoot()
        pinnedLeft = b.left - (vp?.boundsInRoot()?.left ?: 0f); pinnedWidth = b.width
    }

    /** Show the pinned copy: a field has focus and the real button reaches below the visible part of the sheet. */
    fun pinVisible(padPx: Float): Boolean = focused > 0 && pinnedInfo != null && pinnedNaturalBottom > viewportBottom + 1f - 0f * padPx

    /** The span (field-local pixels) to reveal for a focused field with these [coords]; null = nothing known, use the field alone. */
    fun reachRect(coords: LayoutCoordinates, padPx: Float): Rect {
        val w = coords.size.width.toFloat(); val h = coords.size.height.toFloat()
        val viewH = viewport?.takeIf { it.isAttached }?.size?.height?.toFloat() ?: return Rect(0f, 0f, w, h)
        val contentBottom = content?.takeIf { it.isAttached }?.let { runCatching { coords.localPositionOf(it, Offset(0f, it.size.height.toFloat())).y }.getOrNull() }
        val primaryBottom = primaries.values.filter { it.isAttached }.mapNotNull { p -> runCatching { coords.localPositionOf(p, Offset.Zero).y + p.size.height }.getOrNull() }
            .filter { it >= h - 1f }.minOrNull()
        return Rect(0f, 0f, w, reachBottom(h, contentBottom, primaryBottom, viewH, padPx))
    }
}

/** Pure choice of how far below the field's top to reveal (all in the same pixel space, field top = 0). */
fun reachBottom(fieldH: Float, contentBottom: Float?, primaryBottom: Float?, viewH: Float, pad: Float): Float = when {
    contentBottom != null && contentBottom > fieldH && contentBottom + pad <= viewH -> contentBottom + pad
    primaryBottom != null && primaryBottom + pad <= viewH -> primaryBottom + pad
    else -> fieldH
}

val LocalSheetGeometry = staticCompositionLocalOf<SheetGeometry?> { null }

internal fun LayoutCoordinates.rootBottom(): Float = boundsInRoot().bottom
