package chat.cipherline.nativeapp.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClOption
import chat.cipherline.nativeapp.design.ClSearchField
import chat.cipherline.nativeapp.design.ClSegmented
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.PushPage
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.dangerText
import chat.cipherline.nativeapp.design.lumeText
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.PersonFfi
import uniffi.cl_ffi.StoredThemeFfi
import uniffi.cl_ffi.ThemeCheckFfi
import uniffi.cl_ffi.ThemeDefFfi
import uniffi.cl_ffi.ThemePaletteFfi

// Settings → Appearance → Theme (desktop ThemePicker + CustomThemes + CustomThemeEditor + CustomThemeShareDialog),
// spec docs/specs/app-themes.md §5. Every rule comes from the core (uniffi `theme*` functions).

internal fun UInt.c(): Color = Color(this.toInt())

private const val NOTE_MAX = 300

/** The Theme card at the top of Appearance. */
@Composable
internal fun ThemeCard() {
    val prefs = remember { uniffi.cl_ffi.themePreferences() }
    val choice = AppThemes.choice
    val pref = choice?.pref ?: "dark"
    var editor by remember { mutableStateOf<Pair<String?, ThemeDefFfi>?>(null) }   // (library id or null = create, def)
    var share by remember { mutableStateOf<ThemeDefFfi?>(null) }
    var importing by remember { mutableStateOf(false) }
    var actions by remember { mutableStateOf<StoredThemeFfi?>(null) }
    var deleting by remember { mutableStateOf<StoredThemeFfi?>(null) }
    val lib = AppThemes.library
    val full = lib.size >= 24
    // Safe preview (owner 2026-11-26): a tap PREVIEWS a theme (the bar at the bottom: Keep / Revert, ~15 s countdown).
    // Leaving the Theme screen while previewing goes back to the previous theme.
    DisposableEffect(Unit) { onDispose { AppThemes.leaveThemeScreen() } }
    val previewing = AppThemes.preview
    SdCard("Theme") {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("How Cipherline looks on this device. Profile cards, celebrations and the call stage stay dark in every theme. Tap a theme to try it: press Keep to use it, or it goes back by itself.", Cl.Roles.caption, ClTone.Secondary)
            TileGrid(prefs.size) { i ->
                val p = prefs[i]
                val on = pref == p.id
                ThemeTile(p.label, if (previewing?.builtinPref == p.id) "Previewing" else p.description, on, onClick = { AppThemes.previewBuiltin(p.id, p.label) }, picture = {
                    if (p.id == "system") Box(Modifier.fillMaxSize()) {
                        ThemeMini(remember { uniffi.cl_ffi.themeBuiltin("light") }, Modifier.fillMaxSize())
                        ThemeMini(remember { uniffi.cl_ffi.themeBuiltin("dark") }, Modifier.fillMaxSize(), rightHalf = true)
                    } else ThemeMini(remember(p.id) { uniffi.cl_ffi.themeBuiltin(p.id) }, Modifier.fillMaxSize())
                })
            }
            // A wrapping row: at a large font / dyslexia font the Import button drops under the text instead of squeezing it.
            androidx.compose.foundation.layout.FlowRow(Modifier.fillMaxWidth().padding(top = 8.dp), itemVerticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Column(Modifier.weight(1f).widthIn(min = 200.dp)) {
                    ClText("Your themes", Cl.Roles.rowTitle)
                    ClText("Make your own from a few colours. They are saved in your encrypted backups and follow you to your other devices.", Cl.Roles.caption, ClTone.Secondary)
                }
                ClButton("Import", onClick = { importing = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Download, enabled = !full)
            }
            val activeId = AppThemes.activeCustomId()
            TileGrid(lib.size + 1) { i ->
                if (i == lib.size) {
                    ThemeTile("Create theme", if (full) "You have 24 themes. Delete one to add another." else "Nine colours, a live preview, used exactly as you pick them.", false,
                        enabled = !full, onClick = { editor = null to AppThemes.seed() }, picture = {
                            Box(Modifier.fillMaxSize().background(Cl.Colors.surface), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Plus, 26.dp, Cl.Colors.lume) }
                        })
                } else {
                    val t = lib[i]
                    val isPreview = previewing?.libraryId == t.id
                    ThemeTile(t.def.name, if (isPreview) "Previewing" else "${if (t.def.base == "dark") "Dark" else "Light"} base${if (t.def.glow) " · glow" else ""}", t.id == activeId,
                        onClick = { AppThemes.previewCustom(t.id) }, onMore = { actions = t }, picture = { ThemeMini(t.theme, Modifier.fillMaxSize()) })
                }
            }
        }
    }
    actions?.let { t ->
        ClSheet(onDismiss = { actions = null }) { sheet ->
            Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 12.dp, vertical = 8.dp)) {
                ClText(t.def.name, Cl.Roles.modalTitle, modifier = Modifier.padding(horizontal = 8.dp, vertical = 8.dp))
                val inUse = t.id == AppThemes.activeCustomId()
                SheetAction(ClIcons.Eye, if (inUse) "In use" else "Preview", enabled = !inUse) { sheet.close { AppThemes.startPreview(t.def, t.id) } }
                SheetAction(ClIcons.Edit, "Edit") { sheet.close { editor = t.id to t.def } }
                SheetAction(ClIcons.Copy, "Duplicate", enabled = !full) { sheet.close { runCatching { Core.engine.themeDuplicate(t.id) }; AppThemes.refresh() } }
                SheetAction(ClIcons.Share, "Share") { sheet.close { share = t.def } }
                SheetAction(ClIcons.Trash, "Delete", danger = true) { sheet.close { deleting = t } }
            }
        }
    }
    deleting?.let { t ->
        ConfirmDialog(
            "Delete “${t.def.name}”?",
            if (t.id == AppThemes.activeCustomId()) "This is the theme you are using. Cipherline goes back to its base theme. It is also removed from your other devices." else "It is also removed from your other devices.",
            "Delete",
            onConfirm = { deleting = null; runCatching { Core.engine.themeRemove(t.id) }; AppThemes.refresh() },
            onDismiss = { deleting = null },
        )
    }
    PushPage(editor, onBack = { editor = null }) { (id, def) -> ThemeEditorPage(id, def, onShare = { share = it }, onDone = { editor = null }) }
    PushPage(importing, onBack = { importing = false }) { ThemeImportPage(initial = "", fromLink = false, onDone = { importing = false }) }
    var sending by remember { mutableStateOf<ThemeDefFfi?>(null) }
    share?.let { d -> ThemeShareSheet(d, onSend = { sending = d }) { share = null } }
    PushPage(sending, onBack = { sending = null }) { d -> ThemeSendPage(d, onDone = { sending = null }) }
}

/** Two tiles a row on a phone, three on a wide screen. */
@Composable
private fun TileGrid(count: Int, tile: @Composable (Int) -> Unit) {
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        // One tile a row once text is scaled up (Accessibility / OS font size): two columns leave no room for a word.
        val cols = if (androidx.compose.ui.platform.LocalDensity.current.fontScale >= 1.5f) 1 else if (maxWidth >= 520.dp) 3 else 2
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            for (row in (0 until count).chunked(cols)) {
                Row(Modifier.height(androidx.compose.foundation.layout.IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    for (i in row) Box(Modifier.weight(1f).fillMaxHeight()) { tile(i) }
                    repeat(cols - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

@Composable
private fun ThemeTile(label: String, desc: String, selected: Boolean, onClick: () -> Unit, enabled: Boolean = true, onMore: (() -> Unit)? = null, picture: @Composable () -> Unit) {
    val shape = RoundedCornerShape(16.dp)
    Column(
        Modifier.fillMaxSize().clip(shape)
            .border(if (selected) 2.dp else 1.dp, if (selected) Cl.Colors.lume else Cl.Colors.border, shape)
            .background(if (selected) Cl.Colors.lumeTint else Color.Transparent)
            .semantics(mergeDescendants = true) { role = Role.RadioButton; this.selected = selected }
            .clickable(enabled = enabled, onClick = onClick).padding(8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(Modifier.fillMaxWidth().aspectRatio(1.6f).clip(RoundedCornerShape(10.dp))) {
            picture()
            if (onMore != null) ClIconButton(ClIcons.More, onClick = onMore, contentDescription = "Options for $label", modifier = Modifier.align(Alignment.BottomEnd).padding(2.dp).background(Cl.Colors.surface.copy(alpha = 0.85f), CircleShape))
            if (selected) Box(Modifier.align(Alignment.TopEnd).padding(5.dp).size(20.dp).background(Cl.Colors.lume, CircleShape), contentAlignment = Alignment.Center) {
                ClIcon(ClIcons.Check, 13.dp, Cl.Colors.onLume, strokeWidth = 3f)
            }
        }
        // The name gets the tile's full width (the options button sits on the picture), so a large or dyslexia font wraps
        // at word boundaries instead of mid-word beside a 44 dp button.
        Column(Modifier.fillMaxWidth().heightIn(min = 40.dp), verticalArrangement = Arrangement.Center) {
            ClText(label, Cl.Roles.rowTitle)   // no ellipsis: tiles in a row share one height
            ClText(desc, Cl.Roles.caption, ClTone.Tertiary)
        }
    }
}

@Composable
private fun SheetAction(icon: chat.cipherline.nativeapp.design.ClIconData, label: String, enabled: Boolean = true, danger: Boolean = false, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(12.dp)).clickable(enabled = enabled, onClick = onClick).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        val tint = when { !enabled -> Cl.Colors.faint; danger -> Cl.Colors.dangerText; else -> Cl.Colors.text }
        ClIcon(icon, 20.dp, tint)
        ClText(label, Cl.Roles.body, color = tint)
    }
}

/** Desktop ThemePicker `Mini`: a tiny app (rail, list, chat with two messages, composer), painted from [t] only. */
@Composable
internal fun ThemeMini(t: ThemePaletteFfi, modifier: Modifier = Modifier, rightHalf: Boolean = false) {
    Canvas(modifier.semantics { contentDescription = "" }) {
        val w = size.width; val h = size.height
        val x0 = if (rightHalf) w / 2 else 0f
        clipRectHalf(x0, w) {
            drawRect(t.abyss.c())
            // rail
            val railW = w * 0.14f
            for (i in 0..2) drawCircle(if (i == 0) t.lume.c() else t.raise.c(), railW * 0.28f, Offset(railW / 2, h * (0.16f + i * 0.2f)))
            // list
            val lx = railW; val lw = w * 0.28f
            drawRect(t.deep.c(), Offset(lx, 0f), Size(lw, h))
            drawRoundRect(t.raise.c(), Offset(lx + lw * 0.08f, h * 0.1f), Size(lw * 0.84f, h * 0.12f), CornerRadius(4f))
            drawRoundRect(t.lumeText.c(), Offset(lx + lw * 0.16f, h * 0.145f), Size(lw * 0.5f, h * 0.05f), CornerRadius(3f))
            for (i in 1..2) drawRoundRect(t.muted.c(), Offset(lx + lw * 0.16f, h * (0.145f + i * 0.17f)), Size(lw * (if (i == 2) 0.35f else 0.55f), h * 0.045f), CornerRadius(3f))
            // chat
            val cx = lx + lw + w * 0.04f; val cw = w - cx - w * 0.04f
            for (i in 0..1) {
                val y = h * (0.12f + i * 0.26f)
                drawCircle(if (i == 0) t.flash.c() else t.lume.c(), h * 0.055f, Offset(cx + h * 0.055f, y + h * 0.05f))
                drawRoundRect(if (i == 1) t.lumeText.c() else t.text.c(), Offset(cx + h * 0.15f, y), Size(cw * 0.3f, h * 0.05f), CornerRadius(3f))
                drawRoundRect(t.muted.c(), Offset(cx + h * 0.15f, y + h * 0.09f), Size(cw * (if (i == 1) 0.45f else 0.7f), h * 0.045f), CornerRadius(3f))
            }
            drawRoundRect(t.surface.c(), Offset(cx, h * 0.74f), Size(cw, h * 0.16f), CornerRadius(8f))
            drawRoundRect(t.border.c(), Offset(cx, h * 0.74f), Size(cw, h * 0.16f), CornerRadius(8f), style = androidx.compose.ui.graphics.drawscope.Stroke(1.5f))
            drawCircle(t.lume.c(), h * 0.045f, Offset(cx + cw - h * 0.09f, h * 0.82f))
        }
    }
}

private fun androidx.compose.ui.graphics.drawscope.DrawScope.clipRectHalf(x0: Float, w: Float, block: androidx.compose.ui.graphics.drawscope.DrawScope.() -> Unit) {
    if (x0 <= 0f) block() else clipRect(left = x0, right = w) { this.block() }
}

private fun mono(size: Int, color: Color, weight: FontWeight = FontWeight.Normal) = TextStyle(color = color, fontSize = size.sp, fontWeight = weight, lineHeight = (size + 3).sp, fontFamily = Cl.Fonts.nunito)

/**
 * Desktop CustomThemePreview, phone-shaped: a top bar, three messages (a role-coloured name, a mention, a link, code),
 * the composer, a button / toggle / danger row — painted ONLY from [t] (never the app's own theme).
 */
@Composable
internal fun ThemePreviewArt(t: ThemePaletteFfi, modifier: Modifier = Modifier, label: String = "Theme preview") {
    val sh = RoundedCornerShape(14.dp)
    Column(modifier.clip(sh).background(t.abyss.c()).border(1.dp, t.border.c(), sh).semantics(mergeDescendants = true) { contentDescription = label }) {
        Row(Modifier.fillMaxWidth().background(t.deep.c()).padding(horizontal = 10.dp, vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
            BasicText("#", style = mono(13, t.faint.c(), FontWeight.Bold))
            BasicText(" general", style = mono(12, t.text.c(), FontWeight.Bold))
            BasicText("  Projects and show-and-tell", style = mono(10, t.muted.c()), maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            Box(Modifier.background(t.lume.c(), RoundedCornerShape(7.dp)).padding(horizontal = 8.dp, vertical = 3.dp)) { BasicText("Invite", style = mono(10, t.onLume.c(), FontWeight.Bold)) }
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(t.border.c()))
        Column(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
            PreviewMsg(t, "Maya", t.lumeText.c(), "Today 9:41", t.flash.c()) {
                Row { BasicText("New colours are live: ", style = mono(11, t.text.c())); BasicText("cipherline.chat", style = mono(11, t.lumeText.c()).copy(textDecoration = TextDecoration.Underline)) }
            }
            Box(Modifier.fillMaxWidth().background(t.lumeTint.c(), RoundedCornerShape(8.dp)).padding(vertical = 3.dp)) {
                PreviewMsg(t, "Rui", t.text.c(), "Today 9:43", t.lume.c()) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.background(t.lumeTint.c(), RoundedCornerShape(5.dp)).padding(horizontal = 3.dp)) { BasicText("@you", style = mono(11, t.lumeText.c(), FontWeight.Bold)) }
                        BasicText(" check the ", style = mono(11, t.text.c()))
                        Box(Modifier.background(t.sink.c(), RoundedCornerShape(4.dp)).padding(horizontal = 3.dp)) { BasicText("palette", style = mono(10, t.codeKw.c()).copy(fontFamily = Cl.Fonts.mono)) }
                    }
                }
            }
            PreviewMsg(t, "You", t.text.c(), "Today 9:44", t.glow.c()) { BasicText("Looks great. Saving it now.", style = mono(11, t.text.c())) }
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.weight(1f).background(t.surface.c(), RoundedCornerShape(10.dp)).border(1.dp, t.border.c(), RoundedCornerShape(10.dp)).padding(horizontal = 10.dp, vertical = 7.dp)) {
                BasicText("Message #general", style = mono(11, t.faint.c()), maxLines = 1)
            }
            Box(Modifier.size(26.dp).background(t.lume.c(), CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Send, 13.dp, t.onLume.c()) }
        }
        Row(Modifier.fillMaxWidth().background(t.deep.c()).padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.size(8.dp).background(t.okDot.c(), CircleShape)); BasicText("Online", style = mono(10, t.muted.c()))
            Box(Modifier.size(8.dp).background(t.idleDot.c(), CircleShape)); BasicText("Idle", style = mono(10, t.muted.c()))
            Spacer(Modifier.weight(1f))
            Box(Modifier.width(26.dp).height(15.dp).background(t.lumeUi.c(), CircleShape).padding(2.dp), contentAlignment = Alignment.CenterEnd) { Box(Modifier.size(11.dp).background(t.deep.c(), CircleShape)) }
            BasicText("Delete", style = mono(10, t.dangerText.c(), FontWeight.Bold))
        }
    }
}

@Composable
private fun PreviewMsg(t: ThemePaletteFfi, name: String, nameColor: Color, time: String, avatar: Color, body: @Composable () -> Unit) {
    Row(horizontalArrangement = Arrangement.spacedBy(7.dp)) {
        Box(Modifier.size(22.dp).background(avatar, CircleShape))
        Column {
            Row(verticalAlignment = Alignment.CenterVertically) {
                BasicText(name, style = mono(11, nameColor, FontWeight.Bold))
                BasicText("  $time", style = mono(9, t.faint.c()))
            }
            body()
        }
    }
}

/** Create / Edit (desktop CustomThemeEditor): a live preview on top, the controls below, Save at thumb reach. */
@Composable
private fun ThemeEditorPage(libraryId: String?, initial: ThemeDefFfi, onShare: (ThemeDefFfi) -> Unit, onDone: () -> Unit) {
    var draft by remember { mutableStateOf(initial) }
    var nameTouched by remember { mutableStateOf(libraryId != null) }
    var picking by remember { mutableStateOf<Int?>(null) }
    var saveError by remember { mutableStateOf<String?>(null) }
    val check: ThemeCheckFfi = remember(draft) { uniffi.cl_ffi.themeCheck(draft) }
    val used = check.def
    val theme = check.theme
    val knobs = remember { uniffi.cl_ffi.themeKnobs() }
    val presets = remember { uniffi.cl_ffi.themePresets() }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar(if (libraryId == null) "Create theme" else "Edit theme", onBack = onDone, right = {
            if (libraryId != null && used != null) ClIconButton(ClIcons.Share, onClick = { onShare(used) }, contentDescription = "Share")
        })
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).imePadding().padding(horizontal = 14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            // Owner 2026-11-26 (desktop 7a3af7486): every colour is used EXACTLY as picked; nothing is adjusted for contrast.
            ClText("Pick a few colours. Cipherline works out the rest and uses yours exactly as picked.", Cl.Roles.caption, ClTone.Secondary)
            if (theme != null) ThemePreviewArt(theme, Modifier.fillMaxWidth().widthIn(max = 520.dp), "Preview of ${draft.name.ifBlank { "your theme" }}")
            ClInput(draft.name, { nameTouched = true; draft = draft.copy(name = it.take(40)); saveError = null }, label = "Name", placeholder = "My theme")
            ClText("Base", Cl.Roles.fieldLabel, ClTone.Secondary)
            ClSegmented(draft.base, { b -> draft = uniffi.cl_ffi.themeSwitchBase(draft, b) }, listOf(ClOption("dark", "Dark"), ClOption("light", "Light")))
            ClText("Start from", Cl.Roles.fieldLabel, ClTone.Secondary)
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (p in presets) {
                    Row(
                        Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(12.dp))
                            .clickable { draft = p.def.copy(name = if (nameTouched) draft.name else p.def.name) }.padding(horizontal = 10.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Row { for (k in intArrayOf(0, 1, 5, 3)) Box(Modifier.size(width = 7.dp, height = 18.dp).background(Color(android.graphics.Color.parseColor(p.def.colors[k])))) }
                        ClText(p.label, Cl.Roles.label)
                    }
                }
            }
            Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(Cl.Colors.deep).border(1.dp, Cl.Colors.border, RoundedCornerShape(16.dp))) {
                knobs.forEachIndexed { i, k ->
                    if (i > 0) Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border.copy(alpha = 0.5f)))
                    val usedHex = used?.colors?.getOrNull(i) ?: draft.colors[i]
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable { picking = i }.padding(horizontal = 12.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Box(Modifier.size(32.dp).clip(RoundedCornerShape(9.dp)).background(Color(android.graphics.Color.parseColor(draft.colors[i]))).border(1.dp, Cl.Colors.borderStrongish(), RoundedCornerShape(9.dp)))
                        Column(Modifier.weight(1f)) {
                            ClText(k.label, Cl.Roles.rowTitle)
                            ClText(k.hint, Cl.Roles.caption, ClTone.Tertiary)
                        }
                        Column(horizontalAlignment = Alignment.End) {   // stacked: a large font keeps the name/hint column its width
                            // The ratio is INFORMATION only (desktop keeps it): it never blocks Save or changes a colour.
                            ratioFor(k.key, used)?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary) }
                            ClText(usedHex.uppercase(), Cl.Roles.monoSm, ClTone.Tertiary)
                        }
                    }
                }
            }
            Row(Modifier.fillMaxWidth().heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    ClText("Glow", Cl.Roles.rowTitle)
                    ClText("Soft accent glows on buttons and selection, like Dark.", Cl.Roles.caption, ClTone.Tertiary)
                }
                ClToggle(draft.glow, { draft = draft.copy(glow = it) }, Modifier.semantics { contentDescription = "Glow" }, label = null)
            }
            ClText("Verified, warning and status colours are not part of a theme: they keep their meaning and stay visible on your backgrounds.", Cl.Roles.caption, ClTone.Tertiary)
            Spacer(Modifier.height(8.dp))
        }
        Column(Modifier.fillMaxWidth().background(Cl.Colors.deep).navigationBarsPadding().padding(horizontal = 14.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            // No readability verdict any more (desktop 7a3af7486): only a real error (a save failure, an invalid colour) shows.
            val hint = saveError ?: if (!check.ok) check.errorText.ifEmpty { "These colours cannot be used." } else null
            if (hint != null) ClText(hint, Cl.Roles.caption, ClTone.Careful)
            // Large text: Save above Cancel, full width, so neither label breaks mid-word.
            val big = androidx.compose.ui.platform.LocalDensity.current.fontScale >= 1.5f
            androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(8.dp), maxItemsInEachRow = if (big) 1 else 2) {
                ClButton("Cancel", onClick = onDone, variant = ClButtonVariant.Ghost, modifier = Modifier.weight(1f).then(if (big) Modifier.fillMaxWidth() else Modifier), fullWidth = true)
                ClButton(if (libraryId == null) "Save and use" else "Save", onClick = {
                    val d = used ?: return@ClButton
                    val w = runCatching { if (libraryId == null) Core.engine.themeCreate(d) else Core.engine.themeUpdate(libraryId, d) }.getOrNull()
                    if (w?.ok == true) {
                        // A new theme goes on screen through the safe preview (Keep to use it): an unreadable pick can't stick.
                        if (libraryId == null) w.theme?.let { AppThemes.refresh(); AppThemes.startPreview(it.def, it.id) } else AppThemes.refresh()
                        onDone()
                    } else saveError = if (libraryId == null) "Could not save: your themes are still loading, or you already have 24." else "Could not save this theme."
                }, enabled = check.ok, modifier = Modifier.weight(1f).then(if (big) Modifier.fillMaxWidth() else Modifier), fullWidth = true)
            }
        }
    }
    picking?.let { i ->
        ClSheet(onDismiss = { picking = null }) { sheet ->
            Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ClText(knobs[i].label, Cl.Roles.modalTitle)
                ClText(knobs[i].hint, Cl.Roles.caption, ClTone.Secondary)
                ColourPicker(draft.colors[i], knobs[i].label) { hex -> draft = draft.copy(colors = draft.colors.toMutableList().also { it[i] = hex }) }
                ClButton("Done", onClick = { sheet.close {} }, fullWidth = true)
            }
        }
    }
}

private fun Cl.Colors.borderStrongish(): Color = chat.cipherline.nativeapp.design.ClTheme.ext.borderStrong.copy(alpha = 0.6f)

internal fun hexOf(argb: UInt): String = "#%06x".format(argb.toInt() and 0xFFFFFF)

/** The editor shows the contrast for Text / Secondary text (on panels) and Text on accent (on the accent). */
private fun ratioFor(knob: String, d: ThemeDefFfi?): String? {
    d ?: return null
    val bg = when (knob) { "text", "muted" -> d.colors[1]; "onAccent" -> d.colors[5]; else -> return null }
    val fg = d.colors[uniffi.cl_ffi.themeKnobs().indexOfFirst { it.key == knob }]
    return uniffi.cl_ffi.themeFormatRatio(uniffi.cl_ffi.themeContrast(fg, bg))
}

private fun copy(context: android.content.Context, text: String) {
    context.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(ClipData.newPlainText("Cipherline theme", text))
}

/** Share (desktop CustomThemeExportDialog): Send to a friend, copy link / code, system share, save as a file. */
@Composable
internal fun ThemeShareSheet(def: ThemeDefFfi, onSend: () -> Unit, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val link = remember(def) { uniffi.cl_ffi.themeLink(def) }
    val code = remember(def) { uniffi.cl_ffi.themeEncodeCode(def) }
    val theme = remember(def) { uniffi.cl_ffi.themeCheck(def).theme }
    var status by remember { mutableStateOf<String?>(null) }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        status = runCatching { context.contentResolver.openOutputStream(uri)?.use { it.write(uniffi.cl_ffi.themeFileJson(def).toByteArray()) }; "Saved." }.getOrDefault("Could not save the file.")
    }
    ClSheet(onDismiss = onDismiss) { sheet ->
        Column(Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Share “${def.name}”", Cl.Roles.modalTitle)
            ClText("Send it to a friend, or copy a link or code. It holds only a name and colours.", Cl.Roles.caption, ClTone.Secondary)
            if (theme != null) ThemePreviewArt(theme, Modifier.fillMaxWidth(), "Preview of ${def.name}")
            SheetAction(ClIcons.Send, "Send to a friend") { sheet.close { onSend() } }   // the page opens once the sheet is gone (a page never sits under a sheet)
            SheetAction(ClIcons.Link, "Copy link") { copy(context, link); status = "Link copied." }
            SheetAction(ClIcons.Copy, "Copy code") { copy(context, code); status = "Code copied." }
            SheetAction(ClIcons.Share, "Share…") {
                context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link), "Share theme"))
            }
            SheetAction(ClIcons.Download, "Save as file") { save.launch(uniffi.cl_ffi.themeFileName(def.name)) }
            ClText("The theme rides in the part after #, which browsers never send to a server. Opened in a browser, the page reads it on that device.", Cl.Roles.caption, ClTone.Tertiary)
            status?.let { ClText(it, Cl.Roles.caption, ClTone.Accent) }
        }
    }
}

/** "Send to a friend": one friend, an optional note, an ordinary E2EE DM with the note and the link. */
@Composable
internal fun ThemeSendPage(def: ThemeDefFfi, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    var friends by remember { mutableStateOf(runCatching { Core.engine.friends()?.accepted }.getOrNull()) }
    LaunchedEffect(Unit) { runCatching { withContext(Dispatchers.IO) { Core.engine.refreshFriends() } }.onSuccess { friends = it.accepted } }
    var search by remember { mutableStateOf("") }
    var picked by remember { mutableStateOf<PersonFfi?>(null) }
    var note by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var sentTo by remember { mutableStateOf<String?>(null) }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Send “${def.name}”", onBack = onDone)
        Column(Modifier.weight(1f).padding(horizontal = 14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("They get a card with a preview in your DM. End-to-end encrypted, like every message.", Cl.Roles.caption, ClTone.Secondary)
            if (sentTo != null) {
                ClText("Sent to $sentTo. They can preview it and save it from your DM.", Cl.Roles.body)
                ClButton("Send to someone else", onClick = { sentTo = null }, variant = ClButtonVariant.Ghost, fullWidth = true)
                return@Column
            }
            ClSearchField(search, { search = it }, "Search friends")
            val list = friends?.sortedBy { it.username.lowercase() }?.filter { FriendPick.matches(search, listOf(it.username, it.tag)) }
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                when {
                    friends == null -> ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary)
                    friends!!.isEmpty() -> ClEmptyState("No friends yet", "Themes go to friends in your DMs. Add a friend first, or copy the link instead.")
                    list!!.isEmpty() -> ClEmptyState("No friends match “${search.trim()}”", "Check the spelling, or copy the link instead.")
                    else -> for (p in list) {
                        val on = picked?.userId == p.userId
                        Row(
                            Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(12.dp)).background(if (on) Cl.Colors.lumeTint else Color.Transparent)
                                .semantics { selected = on }.clickable { picked = if (on) null else p; error = null }.padding(horizontal = 10.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            ClAvatar(p.userId, p.username, 36.dp)
                            Column(Modifier.weight(1f)) { ClText(p.username, Cl.Roles.rowTitle, maxLines = 1); ClText(p.tag, Cl.Roles.rowMeta, ClTone.Tertiary, maxLines = 1) }
                            if (on) ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume)
                        }
                    }
                }
            }
            ClInput(note, { note = it.take(NOTE_MAX) }, label = "Add a note (optional)", placeholder = "Try my ${def.base} theme")
            error?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
        }
        if (sentTo == null) Row(Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(14.dp), verticalAlignment = Alignment.CenterVertically) {
            ClText(picked?.let { "To ${it.username}" } ?: "Pick a friend", Cl.Roles.caption, ClTone.Secondary, modifier = Modifier.weight(1f))
            ClButton("Send", onClick = {
                val who = picked ?: return@ClButton
                busy = true; error = null
                scope.launch {
                    val ok = runCatching {
                        val conv = Core.engine.openDm(who.userId)
                        withContext(Dispatchers.IO) { Core.engine.sendText(conv.id, uniffi.cl_ffi.themeShareMessage(def, note), null) }
                    }.isSuccess
                    busy = false
                    if (ok) { sentTo = who.username; picked = null; note = "" } else error = "Couldn't send to ${who.username}. Check your connection and try again."
                }
            }, enabled = picked != null, loading = busy, icon = ClIcons.Send)
        }
    }
}

/**
 * Import (desktop CustomThemeImportDialog): paste a code / link / JSON or open a file; the theme is shown before it is
 * saved. [fromLink]: opened from a theme link (chat card or a link from outside the app) — no paste box.
 */
@Composable
internal fun ThemeImportPage(initial: String, fromLink: Boolean, onDone: () -> Unit) {
    val context = LocalContext.current
    var text by remember { mutableStateOf(initial) }
    var fileError by remember { mutableStateOf<String?>(null) }
    var status by remember { mutableStateOf<String?>(null) }
    val parsed = remember(text) { if (text.isBlank()) null else uniffi.cl_ffi.themeParseImport(text) }
    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        fileError = null
        if (uri == null) return@rememberLauncherForActivityResult
        val max = uniffi.cl_ffi.themeFileMaxBytes().toInt()
        runCatching {
            context.contentResolver.openInputStream(uri)?.use { s ->
                val bytes = s.readNBytesCompat(max + 1)
                if (bytes.size > max) fileError = "That file is too large to be a theme." else text = String(bytes, Charsets.UTF_8)
            }
        }.onFailure { fileError = "Could not read that file." }
    }
    val title = if (fromLink) parsed?.def?.let { "Preview “${it.name}”" } ?: "Theme link" else "Import a theme"
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar(title, onBack = onDone)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).imePadding().padding(horizontal = 14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(if (fromLink) "From a theme link. Preview tries it on the whole app; nothing changes until you save it." else "Paste a theme code or link, or open a theme file. You will see it before it is saved.", Cl.Roles.caption, ClTone.Secondary)
            if (!fromLink) {
                ClText("Theme code, link or file contents", Cl.Roles.fieldLabel, ClTone.Secondary)
                Box(Modifier.fillMaxWidth().heightIn(min = 96.dp).clip(RoundedCornerShape(13.dp)).background(Cl.Colors.surface).border(1.dp, Cl.Colors.border, RoundedCornerShape(13.dp)).padding(12.dp)) {
                    if (text.isEmpty()) ClText("clth1.…", Cl.Roles.fieldInput, ClTone.Tertiary)
                    BasicTextField(text, { text = it.take(8192); status = null }, Modifier.fillMaxWidth().semantics { contentDescription = "Theme code, link or file contents" },
                        textStyle = Cl.Roles.monoSm.copy(color = Cl.Colors.text), cursorBrush = SolidColor(Cl.Colors.lume))
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    ClButton("Paste", onClick = {
                        context.getSystemService(ClipboardManager::class.java)?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString()?.let { text = it.take(8192) }
                    }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Copy)
                    ClButton("Open file", onClick = { open.launch(arrayOf("application/json", "text/plain", "*/*")) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Download)
                }
                ClText("Only colours and a name are read. Nothing is fetched.", Cl.Roles.caption, ClTone.Tertiary)
            }
            fileError?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
            if (parsed != null && !parsed.ok) ClText(parsed.errorText, Cl.Roles.body, ClTone.Careful)
            if (parsed?.ok == true) {
                val d = parsed.def!!
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClText(d.name, Cl.Roles.title)
                    ClText("${if (d.base == "dark") "Dark" else "Light"} base${if (d.glow) ", glow" else ""}", Cl.Roles.caption, ClTone.Secondary)
                    // The colours exactly as the sender picked them (no "adjusted for readability" list: desktop 7a3af7486).
                    parsed.theme?.let { ThemePreviewArt(it, Modifier.fillMaxWidth().widthIn(max = 520.dp), "Preview of ${d.name}") }
                }
            }
            status?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
        }
        val d = parsed?.def
        Column(Modifier.fillMaxWidth().background(Cl.Colors.deep).navigationBarsPadding().padding(horizontal = 14.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            val big = androidx.compose.ui.platform.LocalDensity.current.fontScale >= 1.5f   // large text: one full-width button a row
            androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp), maxItemsInEachRow = if (big) 1 else 2) {
                ClButton("Preview", onClick = { if (d != null) { AppThemes.startPreview(d); onDone() } }, variant = ClButtonVariant.Ghost, enabled = d != null, icon = ClIcons.Eye, modifier = Modifier.weight(1f).then(if (big) Modifier.fillMaxWidth() else Modifier), fullWidth = true)
                ClButton("Save", onClick = { if (d != null) AppThemes.save(d).fold({ onDone() }, { status = "Could not save: your themes are still loading, or you already have 24." }) }, variant = ClButtonVariant.Ghost, enabled = d != null, modifier = Modifier.weight(1f).then(if (big) Modifier.fillMaxWidth() else Modifier), fullWidth = true)
            }
            ClButton("Save and use", onClick = { if (d != null) AppThemes.saveAndTry(d).fold({ onDone() }, { status = "Could not save: your themes are still loading, or you already have 24." }) }, enabled = d != null, fullWidth = true)
        }
    }
}

private fun java.io.InputStream.readNBytesCompat(n: Int): ByteArray {
    val out = java.io.ByteArrayOutputStream()
    val buf = ByteArray(4096)
    while (out.size() < n) {
        val r = read(buf, 0, minOf(buf.size, n - out.size()))
        if (r <= 0) break
        out.write(buf, 0, r)
    }
    return out.toByteArray()
}
