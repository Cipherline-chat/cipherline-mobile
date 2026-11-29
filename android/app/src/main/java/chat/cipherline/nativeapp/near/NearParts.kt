package chat.cipherline.nativeapp.near

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIconPath
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdTile
import chat.cipherline.nativeapp.design.SdTone
import chat.cipherline.nativeapp.design.rn

/** Lucide (ISC) glyphs the spec adds; absolute M/L/C/Q/Z only (design/Foundation.parsePath). Arcs are approximated with quadratics. */
object NearIcons {
    private fun i(vararg d: String) = ClIconData(d.map { ClIconPath(it, false, true) })
    val Bluetooth = i("M7 7L17 17L12 22L12 2L17 7L7 17")
    val Wifi = i("M2 8.82Q12 1.18 22 8.82", "M5 12.86Q12 7.14 19 12.86", "M8.5 16.43Q12 13.57 15.5 16.43", "M12 20L12.01 20")
    val WifiOff = i("M2 8.82Q12 1.18 22 8.82", "M5 12.86Q12 7.14 19 12.86", "M8.5 16.43Q12 13.57 15.5 16.43", "M12 20L12.01 20", "M3 3L21 21")
    val Smartphone = i("M7 2L17 2C18.1 2 19 2.9 19 4L19 20C19 21.1 18.1 22 17 22L7 22C5.9 22 5 21.1 5 20L5 4C5 2.9 5.9 2 7 2Z", "M12 18L12.01 18")
    val Laptop = i("M4 6C4 5.45 4.45 5 5 5L19 5C19.55 5 20 5.45 20 6L20 16L4 16Z", "M2 20L22 20")
}

fun platformIcon(platform: String?): ClIconData = if (platform?.lowercase()?.let { "android" in it || "ios" in it || "mobile" in it || "phone" in it } == true) NearIcons.Smartphone else NearIcons.Laptop
fun platformName(platform: String?): String = when (platform?.lowercase()) { "android" -> "Android"; "ios" -> "iPhone"; "windows" -> "Windows PC"; "mac", "macos" -> "Mac"; "linux" -> "Linux"; null, "" -> "Device"; else -> platform }

/** `**bold**` runs inside a string-table entry. */
fun rich(text: String, bold: androidx.compose.ui.graphics.Color = Cl.Colors.text): AnnotatedString = androidx.compose.ui.text.buildAnnotatedString {
    val parts = text.split("**")
    parts.forEachIndexed { i, p -> if (i % 2 == 1) withStyle(SpanStyle(fontWeight = FontWeight(800), color = bold)) { append(p) } else append(p) }
}

@Composable
fun ClRich(text: String, role: TextStyle = Cl.Roles.body, tone: ClTone = ClTone.Secondary, modifier: Modifier = Modifier, align: TextAlign? = null) {
    val a = remember(text) { rich(text) }
    Text(a, modifier, style = role.rn(), color = tone.color, textAlign = align)
}

/** Two device glyphs joined by a dotted line (broken = refusal: grey, a gap in the line; no red, no warning icon). */
@Composable
fun DevicePair(left: ClIconData, right: ClIconData, broken: Boolean = false, live: Boolean = false) {
    val tint = if (broken) Cl.Colors.faint else Cl.Colors.lume
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        GlyphBox(left, tint)
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) { repeat(4) { i -> Box(Modifier.size(4.dp).background(if (broken && i == 1 || broken && i == 2) androidx.compose.ui.graphics.Color.Transparent else tint.copy(alpha = if (live) .8f else .5f), CircleShape)) } }
        GlyphBox(right, tint)
    }
}
@Composable private fun GlyphBox(icon: ClIconData, tint: androidx.compose.ui.graphics.Color) {
    val shape = RoundedCornerShape(14.dp)
    Box(Modifier.size(56.dp).background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape), contentAlignment = Alignment.Center) { ClIcon(icon, 26.dp, tint) }
}

enum class RowState { Trying, Found, NotFound, Next, Skipped }

/** UX spec component 2: Bluetooth + Same Wi-Fi, each a tile, a title, one status line and a trailing state word (polite live region). */
@Composable
fun ProximityCheck(ble: Triple<RowState, String, ClIconData>, lan: Triple<RowState, String, ClIconData>) {
    Column(Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        CheckRow(S.ckBle, ble.first, ble.second, ble.third)
        CheckRow(S.ckLan, lan.first, lan.second, lan.third)
    }
}

@Composable
private fun CheckRow(title: String, st: RowState, line: String, icon: ClIconData) {
    val shape = RoundedCornerShape(14.dp)
    val active = st == RowState.Trying
    val stacked = androidx.compose.ui.platform.LocalDensity.current.fontScale >= 1.4f   // spec §1: at >= 150 % text the state moves under the words
    val (word, tone) = when (st) { RowState.Trying -> S.stTrying to ClTone.Accent; RowState.Found -> S.stOk to ClTone.Ok; RowState.NotFound -> S.stNo to ClTone.Secondary; RowState.Next -> S.stWait to ClTone.Tertiary; RowState.Skipped -> S.stSkip to ClTone.Tertiary }
    Row(
        Modifier.fillMaxWidth().background(if (active) Cl.Colors.lume.copy(alpha = .06f) else Cl.Colors.deep, shape).border(1.dp, if (active) Cl.Colors.lume.copy(alpha = .35f) else Cl.Colors.border, shape).padding(12.dp)
            .semantics(mergeDescendants = true) {},
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        if (!stacked) SdTile(icon, if (st == RowState.Found || active) SdTone.Lume else SdTone.Dim)
        Column(Modifier.weight(1f)) { ClText(title, Cl.Roles.rowTitle); ClText(line, Cl.Roles.caption, ClTone.Secondary); if (stacked) ClText(word, Cl.Roles.labelSm, tone, modifier = Modifier.padding(top = 4.dp)) }
        if (!stacked) ClText(word, Cl.Roles.labelSm, tone)
    }
}

/** A `surface` row with a lume icon: how hints are drawn (never a yellow callout). */
@Composable
fun HintRow(text: String, icon: ClIconData = ClIcons.Info, action: (@Composable () -> Unit)? = null) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().background(Cl.Colors.surface, shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) { ClIcon(icon, 18.dp, Cl.Colors.lume); ClRich(text, Cl.Roles.bodySm, ClTone.Secondary, Modifier.weight(1f)) }
        action?.invoke()
    }
}

/** Calm full-width state page body: two device glyphs, title, body. */
@Composable
fun CalmHeader(title: String, body: String?, broken: Boolean = true, left: ClIconData = NearIcons.Smartphone, right: ClIconData = NearIcons.Laptop) {
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        DevicePair(left, right, broken)
        ClText(title, Cl.Roles.display, align = TextAlign.Center, modifier = Modifier.padding(top = 4.dp))
        if (body != null) ClRich(body, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
    }
}
