package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClSlider
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import uniffi.cl_ffi.ImageThemesFfi

/**
 * Custom profile theme colours and "Match my banner / avatar" — desktop `ProfileCosmeticsSection.tsx` (theme studio),
 * `utils/palette.ts` (clustering: core `palette.rs`), `utils/profileTheme.ts` (`normalizeHex`). The server only stores the
 * `#rrggbb` pair; the card's text stays readable whatever is picked (the viewer's tint is capped for contrast).
 */
internal fun normalizeHex(v: String): String? = Regex("^#?([0-9a-fA-F]{6})$").matchEntire(v.trim())?.let { "#" + it.groupValues[1].lowercase() }

private fun parse(h: String): Color = runCatching { Color(android.graphics.Color.parseColor(h)) }.getOrDefault(Color.Gray)

/** The colours of a picture on this phone (never sent anywhere): decode it small, hand the pixels to the core to cluster. */
internal suspend fun imageThemes(attachmentId: String): ImageThemesFfi? = withContext(Dispatchers.Default) {
    val bytes = runCatching { Core.engine.profileImage(attachmentId) }.getOrNull() ?: return@withContext null
    val decoded = chat.cipherline.nativeapp.core.ImageGuard.decode(bytes, 64)
        ?: chat.cipherline.nativeapp.design.AnimatedMedia.firstFrame(bytes, 64) ?: return@withContext null
    val k = minOf(1f, 64f / maxOf(decoded.width, decoded.height))
    val bmp = if (k < 1f) android.graphics.Bitmap.createScaledBitmap(decoded, (decoded.width * k).toInt().coerceAtLeast(1), (decoded.height * k).toInt().coerceAtLeast(1), true) else decoded
    val px = IntArray(bmp.width * bmp.height)
    bmp.getPixels(px, 0, bmp.width, 0, 0, bmp.width, bmp.height)
    val rgba = ByteArray(px.size * 4)
    px.forEachIndexed { i, c -> rgba[i * 4] = (c shr 16).toByte(); rgba[i * 4 + 1] = (c shr 8).toByte(); rgba[i * 4 + 2] = c.toByte(); rgba[i * 4 + 3] = (c ushr 24).toByte() }
    runCatching { uniffi.cl_ffi.themesFromImage(rgba) }.getOrNull()
}

/**
 * The two extra ways to pick a theme under the presets: "Match my banner/avatar" (a proposal is previewed on the card, then
 * Apply) and "Custom colours" (a picker that saves as you go). [onPreview] shows a pair on the preview card without saving.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ThemeStudio(me: JSONObject, cur: Pair<String, String>?, busy: Boolean, onPreview: (Pair<String, String>?) -> Unit, setTheme: (Pair<String, String>?) -> Unit, customOpen: Boolean = false) {
    val scope = rememberCoroutineScope()
    val bannerId = me.optString("banner_url").takeIf { it.isNotBlank() && it != "null" }
    val avatarId = me.optString("avatar_url").takeIf { it.isNotBlank() && it != "null" }
    val sourceId = bannerId ?: avatarId
    val sourceName = if (bannerId != null) "banner" else "avatar"
    var matching by remember { mutableStateOf(false) }
    var matchError by remember { mutableStateOf(false) }
    var proposals by remember { mutableStateOf<List<Pair<String, String>>?>(null) }
    var proposalAt by remember { mutableStateOf(0) }
    var suggested by remember { mutableStateOf<List<String>>(emptyList()) }
    var editing by remember { mutableStateOf(0) }   // 0 primary, 1 accent
    var draft by remember(cur) { mutableStateOf(cur ?: ("#25e0c8" to "#0e8f7c")) }

    fun loadPalette(then: (ImageThemesFfi) -> Unit) {
        val id = sourceId ?: return
        scope.launch {
            matching = true; matchError = false
            val t = imageThemes(id)
            matching = false
            if (t == null || (t.themes.isEmpty() && t.suggested.isEmpty())) matchError = true else then(t)
        }
    }
    // Saves as you go: a short pause after the last colour change, then one PATCH.
    LaunchedEffect(draft, customOpen) {
        if (!customOpen || draft == cur) return@LaunchedEffect
        onPreview(draft)
        delay(700)
        setTheme(draft); onPreview(null)
    }

    // profile-polish B2: "Custom" is a swatch in the palette now (StyleTab); opening it loads your picture's colours as suggestions.
    LaunchedEffect(customOpen) { if (customOpen && suggested.isEmpty() && sourceId != null) loadPalette { suggested = it.suggested; matchError = false }; if (!customOpen) onPreview(null) }
    Column(Modifier.padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        val shown = proposals
        // B2: in custom mode the picker comes FIRST, right under the live preview; matching follows.
        if (customOpen && proposals == null) {
            ClText("Your own colours", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf("Primary" to draft.first, "Accent" to draft.second).forEachIndexed { i, (name, hex) ->
                    Row(
                        Modifier.weight(1f).heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).background(if (editing == i) Cl.Colors.lume.copy(alpha = 0.1f) else Color.Transparent)
                            .border(1.dp, if (editing == i) Cl.Colors.lume else Cl.Colors.border, RoundedCornerShape(12.dp)).clickable { editing = i }.padding(horizontal = 10.dp)
                            .semantics { contentDescription = "$name colour $hex"; selected = editing == i },
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Box(Modifier.size(22.dp).background(parse(hex), CircleShape).border(1.dp, Cl.Colors.border, CircleShape))
                        Column { ClText(name, Cl.Roles.caption, if (editing == i) ClTone.Accent else ClTone.Secondary); ClText(hex, Cl.Roles.monoSm, ClTone.Tertiary) }
                    }
                }
            }
            val value = if (editing == 0) draft.first else draft.second
            ColourPicker(value, if (editing == 0) "Primary colour" else "Accent colour") { v -> draft = if (editing == 0) v to draft.second else draft.first to v }
            if (suggested.isNotEmpty()) {
                ClText("From your $sourceName", Cl.Roles.caption, ClTone.Tertiary)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    suggested.forEach { h ->
                        Box(Modifier.size(36.dp).background(parse(h), CircleShape).border(1.dp, Cl.Colors.border, CircleShape).clickable { draft = if (editing == 0) h to draft.second else draft.first to h }.semantics { contentDescription = "Use $h" })
                    }
                }
            }
            ClText("Saves as you go. Text on the card stays readable whatever you pick.", Cl.Roles.caption, ClTone.Tertiary)
        }
        if (shown != null) {
            ClText("From your $sourceName", Cl.Roles.rowTitle)
            ClText("Previewing on your card. Apply it to keep it.", Cl.Roles.caption, ClTone.Tertiary)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                shown.forEachIndexed { i, (a, b) ->
                    Box(
                        Modifier.size(56.dp).clip(RoundedCornerShape(14.dp)).background(profileGradient(parse(a), parse(b)))
                            .border(if (i == proposalAt) 2.dp else 1.dp, if (i == proposalAt) Cl.Colors.lume else Cl.Colors.border, RoundedCornerShape(14.dp))
                            .clickable { proposalAt = i; onPreview(a to b) }.semantics { contentDescription = "Option ${i + 1}: $a and $b"; selected = i == proposalAt },
                    )
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton("Apply", { val t = shown[proposalAt]; proposals = null; draft = t; setTheme(t); onPreview(null) }, icon = ClIcons.Check, size = ClButtonSize.Sm, enabled = !busy)
                ClButton("Cancel", { proposals = null; onPreview(null) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
        } else {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton(if (matching) "Reading your $sourceName…" else "Match my $sourceName", {
                    loadPalette { t -> suggested = t.suggested; proposals = t.themes.map { it.primary to it.accent }; proposalAt = 0; proposals?.firstOrNull()?.let(onPreview) }
                }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Image, enabled = sourceId != null && !busy && !matching)
            }
            if (sourceId == null) ClText("Add a banner or an avatar to match its colours.", Cl.Roles.caption, ClTone.Tertiary)
            if (matchError) ClText("Could not read the colours of your $sourceName. Try again, or pick colours yourself.", Cl.Roles.bodySm, ClTone.Careful)
        }
    }
}

/** A saturation/value square, a hue slider and a hex field (desktop `ColourPickerPanel`). */
@Composable
internal fun ColourPicker(hex: String, label: String, onChange: (String) -> Unit) {
    val hsv = remember(hex) { FloatArray(3).also { android.graphics.Color.colorToHSV(android.graphics.Color.parseColor(hex), it) } }
    // Keep the hue while saturation or value hits zero (a grey has no hue of its own).
    var hue by remember { mutableStateOf(hsv[0]) }
    LaunchedEffect(hex) { if (hsv[1] > 0.02f && hsv[2] > 0.02f) hue = hsv[0] }
    var typed by remember(hex) { mutableStateOf(hex) }
    // The square's gesture handlers outlive recompositions: always call the current onChange (B2: stale writes were lost).
    val onChangeNow = androidx.compose.runtime.rememberUpdatedState(onChange)
    fun emit(h: Float, s: Float, v: Float) = onChangeNow.value("#%06x".format(android.graphics.Color.HSVToColor(floatArrayOf(h, s.coerceIn(0f, 1f), v.coerceIn(0f, 1f))) and 0xFFFFFF))
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Canvas(
            Modifier.fillMaxWidth().height(160.dp).clip(RoundedCornerShape(12.dp)).semantics { contentDescription = "$label: saturation and brightness" }
                .pointerInput(hue) { detectTapGestures { o -> emit(hue, o.x / size.width, 1f - o.y / size.height) } }
                .pointerInput(hue) { detectDragGestures(onDragStart = { o -> emit(hue, o.x / size.width, 1f - o.y / size.height) }) { c, _ -> emit(hue, c.position.x / size.width, 1f - c.position.y / size.height) } },
        ) {
            drawRect(Color(android.graphics.Color.HSVToColor(floatArrayOf(hue, 1f, 1f))))
            drawRect(Brush.horizontalGradient(listOf(Color.White, Color.Transparent)))
            drawRect(Brush.verticalGradient(listOf(Color.Transparent, Color.Black)))
            val c = Offset(hsv[1] * size.width, (1f - hsv[2]) * size.height)
            drawCircle(Color.White, 9.dp.toPx(), c, style = androidx.compose.ui.graphics.drawscope.Stroke(2.5.dp.toPx()))
            drawCircle(Color.Black.copy(alpha = 0.35f), 11.dp.toPx(), c, style = androidx.compose.ui.graphics.drawscope.Stroke(1.dp.toPx()))
        }
        ClSlider(hue, { hue = it; emit(it, if (hsv[1] < 0.02f) 0.6f else hsv[1], if (hsv[2] < 0.02f) 0.8f else hsv[2]) }, min = 0f, max = 359f, step = 1f, label = "$label hue")
        ClInput(typed, { t ->
            typed = t
            normalizeHex(t)?.let { onChange(it) }
        }, label = "Hex", placeholder = "#25e0c8", error = if (typed.isNotBlank() && normalizeHex(typed) == null) "Use six hex digits, like #25e0c8." else null)
    }
}
