package chat.cipherline.nativeapp.ui

import android.app.Activity
import android.app.UiModeManager
import android.content.Context
import android.content.res.Configuration
import android.os.Build
import android.os.SystemClock
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.ClPalette
import chat.cipherline.nativeapp.design.ClTheme
import kotlinx.coroutines.delay
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.StoredThemeFfi
import uniffi.cl_ffi.ThemeChoiceFfi
import uniffi.cl_ffi.ThemeDefFfi
import uniffi.cl_ffi.ThemePaletteFfi

/**
 * App themes on the phone (docs/specs/app-themes.md): which theme is on screen, the live preview, and the
 * library as UI state. Every rule (validation, links, library, sync) is in the core; this keeps the
 * screen in step with it. The device's choice is read synchronously before the first frame ([boot]).
 */
object AppThemes {
    /** What a preview shows: a built-in preference (incl. "system"), or a custom theme (saved in the library, or not). */
    sealed interface PreviewTarget {
        val name: String
        data class Builtin(val pref: String, override val name: String) : PreviewTarget
        data class Custom(val def: ThemeDefFfi, val libraryId: String?) : PreviewTarget { override val name: String get() = def.name }
    }

    /**
     * A theme shown on the whole app for a while (desktop startThemePreview), with the safe-preview countdown
     * ([ThemePreviewSession]): Keep makes it the device's theme, anything else goes back. Memory only: a restart is the
     * real theme.
     */
    data class Preview(val target: PreviewTarget, val palette: ThemePaletteFfi, val seq: Int, val deadlineMs: Long) {
        val def: ThemeDefFfi? get() = (target as? PreviewTarget.Custom)?.def
        val libraryId: String? get() = (target as? PreviewTarget.Custom)?.libraryId
        val builtinPref: String? get() = (target as? PreviewTarget.Builtin)?.pref
        val name: String get() = target.name
    }

    /** The countdown rules (pure, unit-tested). */
    private val session = ThemePreviewSession<PreviewTarget>()
    val previewDurationMs: Long get() = session.durationMs
    private fun nowMs(): Long = SystemClock.elapsedRealtime()

    var preview by mutableStateOf<Preview?>(null); private set
    var choice by mutableStateOf<ThemeChoiceFfi?>(null); private set
    var library by mutableStateOf<List<StoredThemeFfi>>(emptyList()); private set
    /** The palette the device would show without a preview. */
    var real by mutableStateOf<ThemePaletteFfi?>(null); private set
    /** A status line for the preview bar (Keep's failure), tied to the preview it belongs to. */
    var previewNote by mutableStateOf<Pair<Int, String>?>(null)

    private var systemDark = true
    private var moreContrast = false
    private var seq = 0
    private val cache = HashMap<ThemePaletteFfi, ClPalette>()
    private var window: android.view.Window? = null

    private fun paletteOf(t: ThemePaletteFfi): ClPalette = synchronized(cache) {
        cache.getOrPut(t) { if (cache.size > 16) cache.clear(); ClTheme.resolve(t) }
    }

    private fun systemState(context: Context) {
        systemDark = (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) != Configuration.UI_MODE_NIGHT_NO
        moreContrast = Build.VERSION.SDK_INT >= 34 && runCatching { context.getSystemService(UiModeManager::class.java).contrast > 0f }.getOrDefault(false)
    }

    /** Before setContent: the stored theme on the very first frame, window background included (no flash). */
    fun boot(activity: Activity) {
        window = activity.window
        systemState(activity)
        refresh()
    }

    /** share-redo: a translucent panel over another app (the share sheet) takes the theme without handing over its window (it stays see-through). */
    fun bootPanel(context: Context) {
        systemState(context)
        refresh()
    }

    /** Re-read the device choice + library from the core and put the right theme on screen. */
    fun refresh() {
        if (!Core.isOpen) return
        runCatching {
            choice = Core.engine.themeChoice()
            library = Core.engine.themeLibrary()
            real = Core.engine.themeActivePalette(systemDark, moreContrast)
        }
        val p = preview
        // A previewed library theme follows a synced edit of itself; a deleted one keeps showing until it ends.
        if (p?.libraryId != null) library.firstOrNull { it.id == p.libraryId }?.let { e -> if (e.def != p.def) preview = p.copy(target = PreviewTarget.Custom(e.def, e.id), palette = e.theme) }
        // A previewed built-in follows the OS for "Sync with system".
        p?.builtinPref?.let { pref -> runCatching { uniffi.cl_ffi.themeForPreference(pref, systemDark, moreContrast) }.getOrNull()?.let { if (it != p.palette) preview = p.copy(palette = it) } }
        apply()
    }

    private fun apply() {
        val target = preview?.palette ?: real ?: return
        val pal = paletteOf(target)
        ClTheme.show(pal)
        window?.let { w -> runCatching { w.setBackgroundDrawable(android.graphics.drawable.ColorDrawable(pal.tokens.colorsAbyss.toArgb())) } }
    }

    fun onSystemChanged(context: Context) {
        val before = systemDark to moreContrast
        systemState(context)
        if (before != (systemDark to moreContrast) && (choice?.pref == "system" || preview?.builtinPref == "system")) refresh()
    }

    // ── user actions (each ends a preview, like desktop's chooseBuiltinTheme / chooseCustomTheme) ──

    fun chooseBuiltin(pref: String) {
        preview = null
        session.clear()
        runCatching { Core.engine.themeChooseBuiltin(pref) }
        refresh()
    }

    fun chooseCustom(id: String) {
        preview = null
        session.clear()
        runCatching { Core.engine.themeChooseCustom(id) }
        refresh()
    }

    // ── the safe preview (owner 2026-11-26): every pick is a preview with a Keep / Revert bar and a countdown ──

    /** A custom theme (theme card in chat, import, a tile's Preview / tap). Restarts the countdown when one runs. */
    fun startPreview(def: ThemeDefFfi, libraryId: String? = null) {
        val palette = libraryId?.let { id -> library.firstOrNull { it.id == id }?.theme } ?: runCatching { uniffi.cl_ffi.themeCheck(def).theme }.getOrNull() ?: return
        begin(PreviewTarget.Custom(def, libraryId), palette)
    }

    /** A built-in tile on the Theme screen. Tapping the theme already in use ends any preview (back to it). */
    fun previewBuiltin(pref: String, label: String) {
        if (choice?.kind == "builtin" && choice?.pref == pref) { revertPreview(); return }
        val palette = runCatching { uniffi.cl_ffi.themeForPreference(pref, systemDark, moreContrast) }.getOrNull() ?: return
        begin(PreviewTarget.Builtin(pref, label), palette)
    }

    /** A "Your themes" tile. Tapping the custom theme already in use ends any preview (back to it). */
    fun previewCustom(id: String) {
        if (activeCustomId() == id) { revertPreview(); return }
        val e = library.firstOrNull { it.id == id } ?: return
        begin(PreviewTarget.Custom(e.def, e.id), e.theme)
    }

    private fun begin(target: PreviewTarget, palette: ThemePaletteFfi) {
        val r = session.start(target, nowMs())
        seq = r.seq
        preview = Preview(target, palette, r.seq, r.deadlineMs)
        previewNote = null
        apply()
    }

    /** Keep: the previewed theme becomes the device's theme the normal way. An unsaved custom theme is saved first. */
    fun keepPreview() {
        val p = preview ?: return
        when (val t = p.target) {
            is PreviewTarget.Builtin -> { session.keep(); chooseBuiltin(t.pref) }
            is PreviewTarget.Custom -> if (t.libraryId != null && library.any { it.id == t.libraryId }) { session.keep(); chooseCustom(t.libraryId) }
                else saveAndUse(t.def).onFailure { previewNote = p.seq to (it.message ?: "Could not save this theme.") }   // the countdown keeps running
        }
    }

    /** Revert (the bar's button): back to the device's real theme. */
    fun revertPreview() { session.revert(); endPreview() }

    /** Leaving the Theme screen while previewing goes back. */
    fun leaveThemeScreen() { if (session.leave() != null) endPreview() }

    /** Android back (button or gesture) while previewing goes back. */
    fun backFromPreview() { session.back(); endPreview() }

    /** The bar's clock: past the deadline the preview goes back by itself. Returns whole seconds left. */
    fun tickPreview(): Int {
        if (session.tick(nowMs()) != null) endPreview()
        return session.secondsLeft(nowMs())
    }

    fun previewSecondsLeft(): Int = session.secondsLeft(nowMs())

    /** Existing callers ("Stop previewing"): the same as Revert. */
    fun stopPreview() = revertPreview()

    private fun endPreview() {
        session.clear()
        if (preview == null) return
        preview = null
        previewNote = null
        apply()
    }

    /** The library entry with this look (desktop sameThemeLook), if saved. */
    fun savedEntryFor(def: ThemeDefFfi): StoredThemeFfi? = library.firstOrNull { uniffi.cl_ffi.themeSameLook(it.def, def) }

    fun activeCustomId(): String? = choice?.takeIf { it.kind == "custom" }?.customId

    /** Save (desktop savePreviewedTheme / the card's Save): add once, keep everything else as it is. */
    fun save(def: ThemeDefFfi): Result<StoredThemeFfi> {
        savedEntryFor(def)?.let { return Result.success(it) }
        val w = runCatching { Core.engine.themeCreate(def) }.getOrNull() ?: return Result.failure(IllegalStateException("Could not save this theme."))
        refresh()
        return if (w.ok && w.theme != null) Result.success(w.theme!!) else Result.failure(IllegalStateException(w.errorText.ifEmpty { "Could not save this theme." }))
    }

    /** Save and use, no questions (Keep on an unsaved previewed theme). */
    fun saveAndUse(def: ThemeDefFfi): Result<StoredThemeFfi> = save(def).onSuccess { chooseCustom(it.id) }

    /**
     * "Save and use" / "Use" buttons (editor, import, theme card in chat): save, then put it on screen through the SAFE
     * preview — Keep makes it the device's theme, otherwise it goes back. A theme the user cannot read can never stick.
     */
    fun saveAndTry(def: ThemeDefFfi): Result<StoredThemeFfi> = save(def).onSuccess { startPreview(it.def, it.id) }

    /** What the picker / "Create theme" seeds from: the theme on screen (built-in colours, or a custom theme's base). */
    fun seed(): ThemeDefFfi {
        val r = real
        return if (r?.customId != null) uniffi.cl_ffi.themeSeed(null, r.scheme) else uniffi.cl_ffi.themeSeed(r?.id ?: "dark", null)
    }
}

/**
 * Wraps the app: follows the OS (dark mode, contrast) for Sync with system, re-reads on own-data changes (sync, restore,
 * edits), and draws the safe preview bar over everything.
 */
@Composable
fun AppThemeHost(content: @Composable () -> Unit) {
    val context = LocalContext.current
    val config = LocalConfiguration.current
    LaunchedEffect(config.uiMode) { AppThemes.onSystemChanged(context) }
    DisposableEffect(context) {
        val mgr = if (Build.VERSION.SDK_INT >= 34) context.getSystemService(UiModeManager::class.java) else null
        val listener = if (Build.VERSION.SDK_INT >= 34) UiModeManager.ContrastChangeListener { AppThemes.onSystemChanged(context) } else null
        if (Build.VERSION.SDK_INT >= 34 && mgr != null && listener != null) mgr.addContrastChangeListener(context.mainExecutor, listener)
        onDispose { if (Build.VERSION.SDK_INT >= 34 && mgr != null && listener != null) mgr.removeContrastChangeListener(listener) }
    }
    LaunchedEffect(Unit) {
        if (!Core.isOpen) return@LaunchedEffect
        Core.events.collect { if (it is EngineEventFfi.OwnDataChanged && it.slot == "themes") AppThemes.refresh() }
    }
    Box(Modifier.fillMaxSize()) {
        content()
        val p = AppThemes.preview
        if (p != null) {
            // Android back (button or predictive gesture) while previewing goes back to the previous theme. Composed only
            // while a preview runs, so it is the newest callback and wins over the page underneath.
            BackHandler { AppThemes.backFromPreview() }
            ThemePreviewBar(p)
        }
    }
}

/**
 * The SAFE preview bar (owner 2026-11-26): "Previewing <Theme>", a countdown, Keep and Revert. It must stay readable and
 * tappable under ANY theme — black on black, zero contrast, a theme that hides every button — so it is drawn OUTSIDE the
 * theme system on purpose: fixed high-contrast colours ([PreviewBarInk]), the system font at its own size (the app's
 * text settings and theme never reach it; the phone's font size is honoured up to 1.3x so it cannot overflow), no
 * opacity, in its own window ([Popup]) above the app's content. Touch targets are 48 dp. Screen readers get a pane title,
 * labelled buttons and a polite live region that announces the start and 10 / 5 seconds left (not every second).
 * No animation at all (Reduce motion safe by construction).
 */
private object PreviewBarInk {
    val Ground = Color(0xFF101010)
    val Ink = Color(0xFFFFFFFF)
    /** White inner frame + black outer ring: the bar's edge shows on a white, a black or any coloured page. */
    val Frame = Color(0xFFFFFFFF)
    val Halo = Color(0xFF000000)
    val KeepFill = Color(0xFFFFFFFF)
    val KeepInk = Color(0xFF000000)
}

@Composable
private fun ThemePreviewBar(p: AppThemes.Preview) {
    var left by remember(p.seq) { mutableStateOf(AppThemes.previewSecondsLeft()) }
    LaunchedEffect(p.seq) {
        while (AppThemes.preview?.seq == p.seq) {
            left = AppThemes.tickPreview()
            delay(250)
        }
    }
    val density = LocalDensity.current
    // The phone's own font size (not the app's text settings, which may be scaled through the theme), capped so the bar
    // never overflows; never smaller than 1x.
    val fontScale = LocalConfiguration.current.fontScale.coerceIn(1f, 1.3f)
    val bottom = WindowInsets.ime.union(WindowInsets.navigationBars).getBottom(density) + with(density) { 16.dp.roundToPx() }
    Popup(
        alignment = Alignment.BottomCenter,
        offset = IntOffset(0, -bottom),
        // Not focusable: the keyboard, TalkBack focus and back stay with the app; the bar is still reachable by touch and TalkBack.
        properties = PopupProperties(focusable = false, dismissOnBackPress = false, dismissOnClickOutside = false, clippingEnabled = false),
    ) {
        CompositionLocalProvider(LocalDensity provides Density(density.density, fontScale)) {
            val shape = RoundedCornerShape(18.dp)
            val name = p.name
            Box(
                Modifier.padding(horizontal = 12.dp).widthIn(max = 520.dp).fillMaxWidth()
                    .border(2.dp, PreviewBarInk.Halo, RoundedCornerShape(20.dp)).padding(2.dp)
                    .clip(shape).background(PreviewBarInk.Ground).border(2.dp, PreviewBarInk.Frame, shape)
                    .semantics { paneTitle = "Theme preview: $name" },
            ) {
                Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    // Spoken: the announcement (start, then 10 s and 5 s left) as a polite live region on the title; its
                    // spoken text changes only at those moments, so TalkBack is not interrupted every second.
                    val spoken = ThemePreviewSession.announcement(name, left, AppThemes.previewDurationMs).ifEmpty { "Previewing $name" }
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        BasicText(
                            "Previewing $name", Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite; contentDescription = spoken },
                            style = TextStyle(color = PreviewBarInk.Ink, fontSize = 16.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Default),
                            maxLines = 2, overflow = TextOverflow.Ellipsis,
                        )
                        // Visible every second; spoken only through the live region below.
                        BasicText(
                            ThemePreviewSession.countdownText(left), Modifier.clearAndSetSemantics {},
                            style = TextStyle(color = PreviewBarInk.Ink, fontSize = 14.sp, lineHeight = 18.sp, fontWeight = FontWeight.Medium, fontFamily = FontFamily.Default),
                            maxLines = 1,
                        )
                    }
                    AppThemes.previewNote?.takeIf { it.first == p.seq }?.second?.let { note ->
                        BasicText(note, style = TextStyle(color = PreviewBarInk.Ink, fontSize = 14.sp, lineHeight = 18.sp, fontFamily = FontFamily.Default))
                    }
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        PreviewBarButton("Revert", "Revert to your previous theme", filled = false, Modifier.weight(1f)) { AppThemes.revertPreview() }
                        PreviewBarButton("Keep", "Keep the theme $name", filled = true, Modifier.weight(1f)) { AppThemes.keepPreview() }
                    }
                }
            }
        }
    }
}

@Composable
private fun PreviewBarButton(label: String, description: String, filled: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Box(
        modifier.heightIn(min = 48.dp).clip(shape)
            .background(if (filled) PreviewBarInk.KeepFill else PreviewBarInk.Ground)
            .border(2.dp, PreviewBarInk.Frame, shape)
            .clickable(role = Role.Button, onClickLabel = description, onClick = onClick)
            .semantics { contentDescription = description }
            .padding(horizontal = 12.dp, vertical = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        BasicText(
            label, Modifier.clearAndSetSemantics {},
            style = TextStyle(color = if (filled) PreviewBarInk.KeepInk else PreviewBarInk.Ink, fontSize = 16.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Default),
            maxLines = 1,
        )
    }
}
