@file:OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.selection.selectable
import chat.cipherline.nativeapp.design.clFocusRing
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.A11y
import chat.cipherline.nativeapp.design.A11yRules
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClOption
import chat.cipherline.nativeapp.design.ClRadioGroup
import chat.cipherline.nativeapp.design.ClSlider
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdSegmented
import chat.cipherline.nativeapp.design.SeaMotion

/**
 * Settings → Accessibility (desktop staging `panes/AccessibilityPane.tsx` + `ReadabilityCards.tsx` +
 * `MotionEffectsCard.tsx`): the same cards in the same order with desktop's labels, choices, defaults and
 * stored values (spec `docs/specs/accessibility.md`). Phone differences: the interface size is held to what
 * the screen can lay out (desktop: the display), "Only on hover or focus" is "Only when tapped", and the
 * phone's own Remove animations always keeps motion reduced. Everything applies at once (design/A11y.kt).
 */
@Composable
internal fun AccessibilityPane() {
    SizeCard()
    MessagesCard()
    TextCard()
    FocusLinksCard()
    PopUpCard()
    MotionEffectsCard()
}

private const val KEY_DENSITY = "cipherline_a11y_density"
private const val KEY_FONT = "cipherline_a11y_font"
private const val KEY_LEADING = "cipherline_a11y_leading"
private const val KEY_TRACKING = "cipherline_a11y_tracking"
private const val KEY_FOCUS = "cipherline_a11y_focus"
private const val KEY_LINKS = "cipherline_a11y_links"
private const val KEY_TIME = "cipherline_a11y_time"
private const val KEY_TOAST = "cipherline_a11y_toast"
private const val KEY_TEXT = "cipherline_msg_text_px"
private const val KEY_GAP = "cipherline_a11y_group_gap"

/**
 * A one-of-few choice as desktop's `A11yChoice` (radiogroup): two options are a segmented track; three are a radio
 * list, which never clips at a large font ("Until I close them" / "24-hour" were cut off in a track at 200 %).
 */
@Composable
private fun Choice(label: String, options: List<Pair<String, String>>, value: String, onPick: (String) -> Unit) {
    if (options.size > 2) { ClRadioGroup(value, onPick, options.map { ClOption(it.first, it.second) }); return }
    val i = options.indexOfFirst { it.first == value }.coerceAtLeast(0)
    SdSegmented(options.map { it.second }, i, { onPick(options[it].first) }, label)
}

/** Value + Reset under a slider (desktop `.a11y-foot`). */
@Composable
private fun SliderFoot(note: String?, canReset: Boolean, resetLabel: String, onReset: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(top = 2.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f)) { note?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary) } }
        // Only when there is something to reset: a disabled ghost button drew brighter than an enabled one in this theme.
        if (canReset) ClButton("Reset", onClick = onReset, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Refresh, contentDescription = resetLabel)
        else Box(Modifier.size(1.dp, 40.dp))
    }
}

// ── Size ─────────────────────────────────────────────────────────────────────────────────────

@Composable
private fun SizeCard() {
    val context = LocalContext.current
    val p = A11y.prefs
    val uiSteps = remember { uniffi.cl_ffi.a11yUiScaleSteps().map { it.toInt() } }
    val textSteps = remember { uniffi.cl_ffi.a11yMessageTextSteps().map { it.toInt() } }
    val stored = A11y.uiScaleStored
    val max = A11y.uiScaleMax
    SdCard("Size") {
        SdRow("Interface size", icon = ClIcons.Expand, first = true, value = "${A11y.uiScaleEffective}%", stacked = true, control = {
            Column {
                ClSlider(
                    A11yRules.indexOf(uiSteps, stored, 100).toFloat(), { i -> A11y.setUiScale(context, A11yRules.stepAt(uiSteps, i)) },
                    min = 0f, max = (uiSteps.size - 1).toFloat(), step = 1f, resetValue = A11yRules.indexOf(uiSteps, 100, 100).toFloat(),
                    label = "Interface size", valueText = { i -> uiScaleValueText(A11yRules.stepAt(uiSteps, i), max) },
                )
                Ticks(uiSteps.map { "$it" }, A11yRules.indexOf(uiSteps, stored, 100), disabledFrom = uiSteps.indexOf(max))
                SliderFoot(
                    note = if (stored > max) "This screen fits up to $max%." else null,
                    canReset = stored != 100, resetLabel = "Reset interface size",
                ) { A11y.setUiScale(context, 100) }
            }
        })
        SdRow("Message text size", icon = ClIcons.FileText, value = "${p.msgTextPx}px", stacked = true, control = {
            Column {
                val px = p.msgTextPx.toInt()
                ClSlider(
                    A11yRules.indexOf(textSteps, px, 15).toFloat(), { i -> A11y.set(KEY_TEXT, A11yRules.stepAt(textSteps, i).toString()) },
                    min = 0f, max = (textSteps.size - 1).toFloat(), step = 1f, resetValue = A11yRules.indexOf(textSteps, 15, 15).toFloat(),
                    label = "Message text size", valueText = { i -> A11yRules.stepAt(textSteps, i).let { if (it == 15) "$it pixels, default" else "$it pixels" } },
                )
                Ticks(textSteps.map { "$it" }, A11yRules.indexOf(textSteps, px, 15))
                SliderFoot(null, canReset = px != 15, resetLabel = "Reset message text size") { A11y.set(KEY_TEXT, null) }
            }
        })
        SamplePreview(withQuote = true)
    }
}

private fun uiScaleValueText(percent: Int, max: Int): String =
    if (percent > max) "$percent percent, limited to $max percent by this screen" else "$percent percent"

/** Step labels under a slider; steps the screen can't hold are dimmed (desktop StepTicks). Decorative for TalkBack. */
@Composable
private fun Ticks(labels: List<String>, active: Int, disabledFrom: Int? = null) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 2.dp).semantics { contentDescription = "" }, horizontalArrangement = Arrangement.SpaceBetween) {
        labels.forEachIndexed { i, l ->
            val off = disabledFrom != null && disabledFrom >= 0 && i > disabledFrom
            // Decorative (TalkBack reads the slider's value): held to 1.3x the OS font so eight labels still fit the track.
            val k = 1f / kotlin.math.max(1f, androidx.compose.ui.platform.LocalDensity.current.fontScale / 1.3f)
            ClText(l, TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(if (i == active) 800 else 600), fontSize = (10.5f * k).sp, lineHeight = (13f * k).sp),
                color = if (i == active) chat.cipherline.nativeapp.design.readableText(Cl.Colors.lume) else if (off) Cl.Colors.faint.copy(alpha = 0.5f) else Cl.Colors.faint)
        }
    }
}

// ── Messages ─────────────────────────────────────────────────────────────────────────────────

@Composable
private fun MessagesCard() {
    val p = A11y.prefs
    SdCard("Messages") {
        SdRow("Message spacing", icon = ClIcons.Grid, first = true, stacked = true, control = {
            Choice("Message spacing", listOf("cozy" to "Cozy", "compact" to "Compact"), p.density) { A11y.set(KEY_DENSITY, it) }
        })
        val gap = p.groupGapEffective.toInt()
        SdRow("Space between message groups", icon = ClIcons.Sliders, value = "${gap}px", stacked = true, control = {
            Column {
                ClSlider(gap.toFloat(), { A11y.set(KEY_GAP, it.toInt().toString()) }, min = 0f, max = 24f, step = 1f,
                    resetValue = (if (p.density == "compact") 4f else 12f), label = "Space between message groups",
                    valueText = { "${it.toInt()} pixels" + if (p.groupGap == null) ", default" else "" })
                SliderFoot(null, canReset = p.groupGap != null, resetLabel = "Reset space between message groups") { A11y.set(KEY_GAP, null) }
            }
        })
        SdRow("Line spacing", icon = ClIcons.Document, stacked = true, control = {
            Choice("Line spacing", listOf("normal" to "Normal", "relaxed" to "Relaxed"), p.leading) { A11y.set(KEY_LEADING, it) }
        })
        SdRow("Letter spacing", icon = ClIcons.Hash, stacked = true, control = {
            Choice("Letter spacing", listOf("normal" to "Normal", "wide" to "Wide"), p.tracking) { A11y.set(KEY_TRACKING, it) }
        })
        SamplePreview(withQuote = false)
    }
}

/**
 * The sample conversation (desktop `.a11y-preview` / `.a11y-chat-sample`): drawn with the same styles the chat
 * uses, so it follows text size, spacing, density, font and underlined links exactly as a real thread does.
 */
@Composable
private fun SamplePreview(withQuote: Boolean) {
    val compact = A11y.compact
    val gap = A11y.groupGap
    val body = A11y.messageStyle(Cl.Roles.body.copy(lineHeight = 20.5.sp))
    val name = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 14.sp, lineHeight = 17.5.sp)
    val time = TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 11.sp, lineHeight = 15.sp)
    val at = remember { java.time.LocalDateTime.of(2026, 11, 20, 9, 41) }
    val clock = A11y.clockText(at)
    val clock2 = A11y.clockText(at.plusMinutes(3))
    val shape = RoundedCornerShape(14.dp)
    Column(
        Modifier.fillMaxWidth().padding(top = 12.dp).background(Cl.Colors.abyss, shape).border(1.dp, Cl.Colors.border, shape).padding(horizontal = 10.dp, vertical = 10.dp)
            .semantics(mergeDescendants = true) { contentDescription = "Sample conversation" },
    ) {
        @Composable
        fun Head(who: String, t: String, tint: androidx.compose.ui.graphics.Color, first: Boolean) {
            Row(Modifier.padding(top = if (first) 0.dp else gap), horizontalArrangement = Arrangement.spacedBy(if (compact) 8.dp else 12.dp)) {
                Box(Modifier.size(if (compact) 24.dp else 36.dp).background(tint, CircleShape), contentAlignment = Alignment.Center) {
                    ClText(who.take(1), Cl.Roles.label, color = Cl.Colors.onLume)
                }
                Column(Modifier.weight(1f)) {
                    androidx.compose.foundation.layout.FlowRow(itemVerticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClText(who, name, color = Cl.Colors.text); ClText("Today at $t", time, ClTone.Tertiary, maxLines = 1)
                    }
                    if (who == "Mara") {
                        if (withQuote) ClText("Replying to Theo: are we still on for tonight?", A11y.messageSized(TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 12.sp, lineHeight = 16.sp)), ClTone.Secondary, modifier = Modifier.padding(bottom = 2.dp))
                        val linked = androidx.compose.ui.text.buildAnnotatedString {
                            append("Are we still on for tonight? I put the plan in ")
                            withStyle(androidx.compose.ui.text.SpanStyle(color = chat.cipherline.nativeapp.design.readableText(Cl.Colors.lume), textDecoration = if (A11y.prefs.underlineLinks) TextDecoration.Underline else null)) { append("this doc") }
                            append(".")
                        }
                        androidx.compose.material3.Text(linked, style = body, color = Cl.Colors.text.copy(alpha = 0.9f))
                    } else androidx.compose.material3.Text("On my way.", style = body, color = Cl.Colors.text.copy(alpha = 0.9f))
                }
            }
        }
        Head("Mara", clock, Cl.Colors.lume, first = true)
        Row(Modifier.padding(top = if (compact) 1.dp else 2.dp)) {
            Box(Modifier.widthIn(min = if (compact) 32.dp else 48.dp))
            androidx.compose.material3.Text("Yes! Bring the notes, and a charger if you have a spare.", style = body, color = Cl.Colors.text.copy(alpha = 0.9f))
        }
        Head("Theo", clock2, Cl.Colors.glow, first = false)
    }
}

// ── Text ─────────────────────────────────────────────────────────────────────────────────────

@Composable
private fun TextCard() {
    val p = A11y.prefs
    val now = remember { java.time.LocalTime.of(9, 41) }
    SdCard("Text") {
        SdRow("Font", icon = ClIcons.FileText, first = true, stacked = true, control = {
            // Each option drawn in its own face (desktop A11yChoice per-option style).
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                for ((v, l) in listOf("default" to "Default (Nunito)", "atkinson" to "Atkinson Hyperlegible", "lexend" to "Lexend", "opendyslexic" to "OpenDyslexic")) {
                    FontOption(l, A11y.familyFor(v) ?: NunitoSample, p.font == v) { A11y.set(KEY_FONT, v) }
                }
            }
        })
        SdRow("Time format", icon = ClIcons.Clock, value = "Now: ${A11y.clockText(now)}", stacked = true, control = {
            Choice("Time format", listOf("auto" to "Automatic", "12h" to "12-hour", "24h" to "24-hour"), p.timeFormat) { A11y.set(KEY_TIME, it) }
        })
    }
}

/** Nunito for the "Default" sample — a family the font swap leaves alone (it is not the app's own `Cl.Fonts.nunito` instance). */
private val NunitoSample = androidx.compose.ui.text.font.FontFamily(androidx.compose.ui.text.font.Font(chat.cipherline.nativeapp.R.font.nunito_bold, FontWeight(700)))

@Composable
private fun FontOption(label: String, family: androidx.compose.ui.text.font.FontFamily, selected: Boolean, onPick: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp)
            .background(if (selected) Cl.Colors.lume.copy(alpha = 0.12f) else androidx.compose.ui.graphics.Color.Transparent, shape)
            .border(1.dp, if (selected) Cl.Colors.lume.copy(alpha = 0.5f) else Cl.Colors.border, shape)
            .clFocusRing(12.dp)
            .selectable(selected, role = androidx.compose.ui.semantics.Role.RadioButton, onClick = onPick)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(20.dp).border(2.dp, if (selected) Cl.Colors.lume else Cl.Colors.faint, CircleShape), contentAlignment = Alignment.Center) {
            if (selected) Box(Modifier.size(10.dp).background(Cl.Colors.lume, CircleShape))
        }
        androidx.compose.material3.Text(label, style = TextStyle(fontFamily = family, fontWeight = FontWeight(700), fontSize = 15.sp, lineHeight = 20.sp), color = if (selected) Cl.Colors.text else Cl.Colors.muted)
    }
}

// ── Focus and links ──────────────────────────────────────────────────────────────────────────

@Composable
private fun FocusLinksCard() {
    val p = A11y.prefs
    SdCard("Focus and links") {
        SdRow("Always show focus outline", icon = ClIcons.Scan, first = true,
            info = "A strong ring around whatever has focus when you move with a keyboard or Switch Access.",
            control = { ClToggle(p.focusAlways, { A11y.set(KEY_FOCUS, if (it) "on" else "off") }) })
        SdRow("Underline links", icon = ClIcons.Link, control = { ClToggle(p.underlineLinks, { A11y.set(KEY_LINKS, if (it) "on" else "off") }) })
    }
}

// ── Notifications that stay ──────────────────────────────────────────────────────────────────

@Composable
private fun PopUpCard() {
    val p = A11y.prefs
    SdCard("Notifications that stay") {
        SdRow("Pop-up duration", icon = ClIcons.Bell, first = true, stacked = true,
            info = "The small pop-ups inside the app. Normal is about 4 seconds, Long is twice that, and Until I close them stays until you swipe it away.",
            control = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Choice("Pop-up duration", listOf("normal" to "Normal", "long" to "Long", "sticky" to "Until I close them"), p.toast) { A11y.set(KEY_TOAST, it) }
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                        ClButton("Show a sample", onClick = { InAppBanner.show("a11y-sample", "Sample pop-up", "This is how long a pop-up stays with your setting.", null) },
                            variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                    }
                }
            })
    }
}

// ── Motion & effects ─────────────────────────────────────────────────────────────────────────

@Composable
private fun MotionEffectsCard() {
    val p = A11y.prefs
    val os = A11y.osReduced
    SdCard("Motion & effects", footer = "Calls, screen sharing and video are never affected.") {
        SdRow("Reduce motion", icon = ClIcons.Sliders, first = true, stacked = true,
            value = when {
                os -> "Reduced by your phone’s setting."
                A11y.reduced -> "Motion is reduced right now."
                else -> "Full motion right now."
            },
            control = {
                ClRadioGroup(p.reduceMotion, { A11y.setMotion("reduce", it) }, listOf(
                    ClOption("system", "Follow my phone"), ClOption("on", "Always reduce"), ClOption("off", "Allow full motion"),
                ))
            })
        val shown = p.animatedImages ?: if (A11y.legacyAutoplayGifs) "always" else "hover"
        SdRow("Animated images", icon = ClIcons.Image, tone = if (shown == "never") chat.cipherline.nativeapp.design.SdTone.Dim else chat.cipherline.nativeapp.design.SdTone.Lume, stacked = true,
            info = "GIFs, animated emoji, and animated profile pictures, server icons and banners. A paused GIF shows its first frame and a play button. Some GIFs from other people flash; “Only when tapped” or “Never” keeps them still until you play one.",
            control = {
                ClRadioGroup(shown, { A11y.setMotion("images", it) }, listOf(
                    ClOption("always", "Play automatically"), ClOption("hover", "Only when tapped"), ClOption("never", "Never"),
                ))
            })
        SdRow("Celebrations and effects", icon = ClIcons.Star, tone = if (p.effects) chat.cipherline.nativeapp.design.SdTone.Lume else chat.cipherline.nativeapp.design.SdTone.Dim,
            info = "Confetti, the Pro welcome card, gift unwrapping, high-fives, first-friend and level-up moments. When off, each one still happens, as a still picture with no movement.",
            control = { ClToggle(p.effects, { A11y.setMotion("effects", it.toString()) }) })
        SdRow("Home ambience", icon = ClIcons.Eye, enabled = p.effects, control = {
            ClToggle(SeaMotion.enabled, { SeaMotion.enabled = it; runCatching { Core.engine.setSetting(SeaMotion.KEY, it.toString()) } }, enabled = p.effects)
        })
        SdRow("Marine snow", icon = ClIcons.Calendar, value = "1 Dec – 6 Jan", enabled = p.effects, control = {
            ClToggle(Seasonal.enabled, { Seasonal.enabled = it; runCatching { Core.engine.setSetting(Seasonal.KEY, it.toString()) } }, enabled = p.effects)
        })
    }
}
