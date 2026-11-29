package chat.cipherline.nativeapp.ui.onboarding

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClEase
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import uniffi.cl_ffi.RetentionLaneFfi

/**
 * Step 1: Storage (desktop steps/StorageStep.tsx). Presets + a three-lane timeline: drag along a
 * lane, or tap a value for the full list. Continue writes all six per-type windows through the
 * core's retention defaults (the same ones Settings → Storage edits) and does not advance if
 * that fails.
 */
private val MSG_WINDOWS = listOf("1wk", "1mo", "3mo", "6mo", "1y", "never")
private val FILE_WINDOWS = listOf("24h", "1wk", "1mo", "3mo", "6mo", "1y", "never")
private val POS = mapOf("24h" to 1, "1wk" to 2, "1mo" to 3, "3mo" to 4, "6mo" to 5, "1y" to 6, "never" to 7)
private const val STOPS = 7
private val RULER = listOf("Today", "24h", "1 wk", "1 mo", "3 mo", "6 mo", "1 yr", "∞")
private val PRESETS = listOf("rec" to "Recommended", "all" to "Keep everything", "less" to "Keep less")

private data class LaneMeta(val name: String, val icon: ClIconData)
private val LANE_META = mapOf(
    "dm" to LaneMeta("Direct messages", ClIcons.Chat),
    "group" to LaneMeta("Group chats", ClIcons.Users),
    "server" to LaneMeta("Servers", ClIcons.Servers),
)

private fun label(w: String) = uniffi.cl_ffi.retentionLabel(w)

/** The nearest real window for a fraction along the track (messages bottom out at 1 wk). */
private fun windowAt(file: Boolean, fraction: Float): String {
    val list = if (file) FILE_WINDOWS else MSG_WINDOWS
    val stop = Math.round(fraction.coerceIn(0f, 1f) * STOPS)
    val want = maxOf(stop, POS.getValue(list.first()))
    return list.firstOrNull { POS[it] == want } ?: list.last()
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun StorageStep(onNext: () -> Unit, onBack: (() -> Unit)?) {
    // A device that already chose (resume / Back) starts from it; otherwise Recommended.
    var lanes by remember {
        mutableStateOf(
            if (runCatching { Core.engine.storageChoiceMade() }.getOrDefault(false)) Core.engine.currentStorageChoice()
            else uniffi.cl_ffi.storagePreset("rec"),
        )
    }
    val preset = remember(lanes) { uniffi.cl_ffi.detectStoragePreset(lanes) }
    var error by remember { mutableStateOf<String?>(null) }
    var menu by remember { mutableStateOf<Pair<String, Boolean>?>(null) }

    fun edit(lane: String, file: Boolean, w: String) {
        error = null
        lanes = lanes.map { if (it.lane != lane) it else if (file) it.copy(file = w) else it.copy(message = w) }
    }

    StepPage(
        eyebrow = "Storage",
        title = "Your history lives on this device.",
        lede = "Your messages are encrypted before they leave, and your history is kept here, on this phone. So you decide how long it stays. Pick one, and fine-tune it whenever you like.",
        onBack = onBack,
        onNext = {
            error = null
            runCatching { Core.engine.applyStorageChoice(lanes) }
                .onSuccess { onNext() }
                .onFailure { error = it.message?.takeIf { m -> m.isNotBlank() } ?: "Couldn’t save your storage settings. Try again." }
        },
        error = error,
    ) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            WherePill(ClIcons.Phone, "This phone", "keeps your history", false)
            WherePill(ClIcons.Offline, "Our servers", "can’t read a word", true)
        }
        // Presets (a radio group).
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp),
            modifier = Modifier.background(Cl.Colors.sink, RoundedCornerShape(15.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(15.dp)).padding(4.dp)) {
            PRESETS.forEach { (id, name) -> PresetChip(name, preset == id) { error = null; lanes = uniffi.cl_ffi.storagePreset(id) } }
            if (preset == "custom") PresetChip("Custom", true) {}
        }
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            Legend(Cl.Colors.lume, "Messages", 8)
            Legend(Cl.Colors.glow, "Files & media", 6)
        }
        Column(
            Modifier.fillMaxWidth().background(Cl.Colors.deep.copy(alpha = 0.72f), RoundedCornerShape(20.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(20.dp)).padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Ruler()
            lanes.forEachIndexed { i, l -> LaneRow(l, i, onEdit = ::edit, onMenu = { file -> menu = l.lane to file }) }
        }
        Foot("This is for this device only: it doesn’t sync and isn’t in backups. Change it any time in Settings → Storage. “Forever” keeps things here until you delete them.")
    }

    menu?.let { (lane, file) ->
        val current = lanes.first { it.lane == lane }.let { if (file) it.file else it.message }
        ValueSheet(
            title = "${LANE_META.getValue(lane).name}: ${if (file) "keep files for" else "keep messages for"}",
            options = (if (file) FILE_WINDOWS else MSG_WINDOWS).reversed(),
            current = current,
            onPick = { edit(lane, file, it); menu = null },
            onDismiss = { menu = null },
        )
    }
}

@Composable
private fun WherePill(icon: ClIconData, bold: String, rest: String, server: Boolean) {
    Row(
        Modifier.background(Cl.Colors.text.copy(alpha = 0.035f), RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.text.copy(alpha = 0.07f), RoundedCornerShape(12.dp)).padding(start = 8.dp, end = 12.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        val c = if (server) Cl.Colors.flash else Cl.Colors.lume
        Box(Modifier.size(26.dp).background(c.copy(alpha = if (server) 0.10f else 0.12f), RoundedCornerShape(8.dp)), contentAlignment = Alignment.Center) { ClIcon(icon, 14.dp, c) }
        ClText(bold, Cl.Roles.labelSm)
        ClText(rest, Cl.Roles.bodySm, ClTone.Secondary)
    }
}

@Composable
private fun PresetChip(name: String, on: Boolean, onClick: () -> Unit) {
    val shape = RoundedCornerShape(11.dp)
    Box(
        Modifier.heightIn(min = 40.dp).clip(shape)
            .background(if (on) Cl.Colors.surface else Cl.Colors.sink, shape)
            .border(if (on) 1.5.dp else 0.dp, if (on) Cl.Colors.lume else Cl.Colors.sink, shape)
            .clickable(onClick = onClick)
            .semantics { role = Role.RadioButton; selected = on }
            .padding(horizontal = 13.dp, vertical = 9.dp),
        contentAlignment = Alignment.Center,
    ) { ClText(name, Cl.Roles.segment, if (on) ClTone.Body else ClTone.Secondary) }
}

@Composable
private fun Legend(c: androidx.compose.ui.graphics.Color, text: String, h: Int) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Box(Modifier.size(16.dp, h.dp).background(c, RoundedCornerShape(4.dp)))
        ClText(text, Cl.Roles.caption, ClTone.Secondary)
    }
}

@Composable
private fun Ruler() {
    BoxWithConstraints(Modifier.fillMaxWidth().height(14.dp)) {
        val w = maxWidth
        RULER.forEachIndexed { i, t ->
            // Labels hug the track's ends; the inner ones are centred on their stop.
            val x = w * (i.toFloat() / STOPS)
            val shift = when (i) { 0 -> 0.dp; STOPS -> (-14).dp; else -> (-10).dp }
            if (i == 0 || i == 3 || i == 5 || i == STOPS) ClText(t, Cl.Roles.monoSm, if (i == STOPS) ClTone.Accent else ClTone.Tertiary, modifier = Modifier.padding(start = (x + shift).coerceAtLeast(0.dp)))
        }
    }
}

@Composable
private fun LaneRow(l: RetentionLaneFfi, index: Int, onEdit: (String, Boolean, String) -> Unit, onMenu: (Boolean) -> Unit) {
    val meta = LANE_META.getValue(l.lane)
    val reduce = LocalReduceMotion.current
    val haptics = LocalHapticFeedback.current
    // Bars grow from zero on the first paint (lanes 90 ms apart, files 120 ms after messages).
    val m = remember { Animatable(if (reduce) POS.getValue(l.message) / STOPS.toFloat() else 0f) }
    val f = remember { Animatable(if (reduce) POS.getValue(l.file) / STOPS.toFloat() else 0f) }
    var first by remember { mutableStateOf(true) }
    LaunchedEffect(l.message) {
        val target = POS.getValue(l.message) / STOPS.toFloat()
        if (reduce) m.snapTo(target) else { if (first) kotlinx.coroutines.delay(150L + index * 90L); m.animateTo(target, tween(if (first) 900 else 450, easing = ClEase.decelerate)) }
    }
    LaunchedEffect(l.file) {
        val target = POS.getValue(l.file) / STOPS.toFloat()
        if (reduce) f.snapTo(target) else { if (first) kotlinx.coroutines.delay(270L + index * 90L); f.animateTo(target, tween(if (first) 900 else 450, easing = ClEase.decelerate)); first = false }
    }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.size(30.dp).background(Cl.Colors.lume.copy(alpha = 0.10f), RoundedCornerShape(10.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.22f), RoundedCornerShape(10.dp)), contentAlignment = Alignment.Center) {
                ClIcon(meta.icon, 15.dp, Cl.Colors.lume)
            }
            ClText(meta.name, Cl.Roles.rowTitle, modifier = Modifier.weight(1f))
        }
        // The track: touch a lane's upper half for messages, lower half for files, and drag.
        var dragFile by remember { mutableStateOf(false) }
        Canvas(
            Modifier.fillMaxWidth().height(36.dp)
                .semantics { contentDescription = "${meta.name}: messages ${label(l.message)}, files ${label(l.file)}"; stateDescription = "Drag to change, or tap the values below" }
                .pointerInput(l.lane) {
                    detectTapGestures { p ->
                        val file = p.y > size.height * 0.55f
                        onEdit(l.lane, file, windowAt(file, p.x / size.width)); haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                    }
                }
                .pointerInput(l.lane) {
                    detectHorizontalDragGestures(
                        onDragStart = { p -> dragFile = p.y > size.height * 0.55f },
                        onHorizontalDrag = { ch, _ -> onEdit(l.lane, dragFile, windowAt(dragFile, ch.position.x / size.width)) },
                    )
                },
        ) {
            // Grid lines at each stop.
            for (i in 0..STOPS) drawLine(Cl.Colors.muted.copy(alpha = 0.09f), Offset(size.width * i / STOPS, 0f), Offset(size.width * i / STOPS, size.height), strokeWidth = 1f)
            val r = CornerRadius(6.dp.toPx())
            val mw = size.width * m.value
            drawRoundRect(Brush.horizontalGradient(listOf(Cl.Colors.lume.copy(alpha = 0.28f), Cl.Colors.lume), endX = mw.coerceAtLeast(1f)), Offset(0f, 7.dp.toPx()), Size(mw, 10.dp.toPx()), r)
            val fw = size.width * f.value
            drawRoundRect(Brush.horizontalGradient(listOf(Cl.Colors.glow.copy(alpha = 0.2f), Cl.Colors.glow), endX = fw.coerceAtLeast(1f)), Offset(0f, 22.dp.toPx()), Size(fw, 6.dp.toPx()), r)
            // Handles on the bar ends.
            drawCircle(Cl.Colors.lume, 7.dp.toPx(), Offset(mw.coerceIn(7.dp.toPx(), size.width - 7.dp.toPx()), 12.dp.toPx()))
            drawCircle(Cl.Colors.glow, 5.5f.dp.toPx(), Offset(fw.coerceIn(6.dp.toPx(), size.width - 6.dp.toPx()), 25.dp.toPx()))
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ValueButton(label(l.message), null, Cl.Colors.lume, "${meta.name}: messages kept for ${label(l.message)}") { onMenu(false) }
            ValueButton(label(l.file), "files", Cl.Colors.glow, "${meta.name}: files kept for ${label(l.file)}") { onMenu(true) }
        }
    }
}

@Composable
private fun ValueButton(text: String, suffix: String?, c: androidx.compose.ui.graphics.Color, desc: String, onClick: () -> Unit) {
    Row(
        Modifier.heightIn(min = 40.dp).clip(RoundedCornerShape(10.dp)).background(c.copy(alpha = 0.08f)).clickable(onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = desc; role = Role.DropdownList }
            .padding(horizontal = 10.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        ClText(text, Cl.Roles.labelSm, color = c)
        if (suffix != null) ClText(suffix, Cl.Roles.caption, ClTone.Tertiary)
        ClIcon(ClIcons.ChevronDown, 13.dp, Cl.Colors.faint)
    }
}

@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun ValueSheet(title: String, options: List<String>, current: String, onPick: (String) -> Unit, onDismiss: () -> Unit) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
            ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 8.dp, bottom = 8.dp))
            options.forEach { o ->
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).clickable { onPick(o) }
                        .semantics { role = Role.RadioButton; selected = o == current }.padding(horizontal = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    ClText(label(o), Cl.Roles.actionItem, if (o == current) ClTone.Accent else ClTone.Body, modifier = Modifier.weight(1f))
                    if (o == current) ClIcon(ClIcons.Check, 16.dp, Cl.Colors.lume)
                }
            }
        }
    }
}
