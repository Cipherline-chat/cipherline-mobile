package chat.cipherline.nativeapp.ui

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone

/**
 * The card under a message that carries a theme link (desktop ThemeLinkEmbed). Decided on this device from the link
 * itself: no fetch, no server, no link preview. A crafted link can only produce a valid theme — colours exactly as the
 * sender picked them (the core's validator; no readability guard since desktop 7a3af7486) — or the "can't be read" card.
 * Never applied automatically: Preview (memory only, the safe-preview bar with its countdown), Save, Save and use.
 */
@Composable
internal fun ThemeLinkCard(url: String) {
    val parsed = remember(url) { runCatching { uniffi.cl_ffi.themeParseLink(url) }.getOrNull() }
    val shape = RoundedCornerShape(14.dp)
    if (parsed == null || parsed.kind == "none") return
    if (parsed.kind != "ok" || parsed.def == null || parsed.theme == null) {
        Row(
            Modifier.widthIn(max = 360.dp).fillMaxWidth().clip(shape).background(Cl.Colors.surface).border(1.dp, Cl.Colors.border, shape).padding(12.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            ClIcon(ClIcons.Link, 18.dp, Cl.Colors.faint)
            Column {
                ClText("Theme link can’t be read", Cl.Roles.rowTitle)
                ClText("It may be cut off or damaged. Ask for the link again.", Cl.Roles.caption, ClTone.Secondary)
            }
        }
        return
    }
    val def = parsed.def!!
    val theme = parsed.theme!!
    var status by remember { mutableStateOf<Pair<Boolean, String>?>(null) }
    val saved = AppThemes.savedEntryFor(def)
    val inUse = saved != null && saved.id == AppThemes.activeCustomId()
    val previewing = AppThemes.preview?.def?.let { uniffi.cl_ffi.themeSameLook(it, def) } == true
    val full = AppThemes.library.size >= 24
    Column(
        Modifier.widthIn(max = 360.dp).fillMaxWidth().clip(shape).background(Cl.Colors.deep).border(1.dp, Cl.Colors.border, shape).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClIcon(ClIcons.Eye, 13.dp, Cl.Colors.lume)
            ClText("Cipherline theme", Cl.Roles.sectionLabel, ClTone.Accent, uppercase = true)
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            ClText(def.name, Cl.Roles.rowTitle, maxLines = 1, modifier = Modifier.weight(1f))
            ClText("${if (def.base == "dark") "Dark" else "Light"}${if (def.glow) " · glow" else ""}", Cl.Roles.caption, ClTone.Tertiary)
        }
        ThemePreviewArt(theme, Modifier.fillMaxWidth(), "Preview of the theme ${def.name}")
        Row(Modifier.semantics(mergeDescendants = true) { contentDescription = "Theme colours" }, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for (k in intArrayOf(0, 1, 2, 3, 5, 7)) Box(Modifier.size(20.dp).clip(CircleShape).background(Color(android.graphics.Color.parseColor(def.colors[k]))).border(1.dp, Cl.Colors.border, CircleShape))
        }
        status?.let { (ok, text) -> ClText(text, Cl.Roles.caption, if (ok) ClTone.Accent else ClTone.Careful) }
        // Larger text (Accessibility / OS font size): one full-width button a row, so "Previewing" never breaks mid-word.
        val big = androidx.compose.ui.platform.LocalDensity.current.fontScale >= 1.15f
        androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp), maxItemsInEachRow = if (big) 1 else 2) {
            ClButton(if (previewing) "Previewing" else "Preview", onClick = { AppThemes.startPreview(def, saved?.id) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !inUse, modifier = Modifier.weight(1f).then(if (big) Modifier.fillMaxWidth() else Modifier), fullWidth = true)
            ClButton(if (saved != null) "Saved" else "Save", onClick = {
                AppThemes.save(def).fold({ status = true to "Saved to your themes as ${it.def.name}." }, { status = false to (if (full) "You have 24 themes. Delete one to add another." else "Could not save this theme.") })
            }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = saved == null && !full, modifier = Modifier.weight(1f).then(if (big) Modifier.fillMaxWidth() else Modifier), fullWidth = true)
        }
        ClButton(if (inUse) "In use" else if (saved != null) "Use" else "Save and use", onClick = {
            val was = saved
            // Through the safe preview: the bar asks to Keep it (or it goes back by itself).
            AppThemes.saveAndTry(def).fold(
                { status = true to (if (was != null) "Trying ${it.def.name}. Press Keep to use it." else "Saved. Trying ${it.def.name}: press Keep to use it.") },
                { status = false to (if (full) "You have 24 themes. Delete one to add another." else "Could not save this theme.") },
            )
        }, size = ClButtonSize.Sm, enabled = !inUse && (saved != null || !full), fullWidth = true)
    }
}

/**
 * Theme links opened from OUTSIDE the app (App Link `https://cipherline.chat/theme#…`, `cipherline://theme#…`): parked
 * here (memory only) until signed in, then shown as the import page "from a link". Nothing is saved or applied by opening.
 */
object ThemeLinks {
    var pending by mutableStateOf<String?>(null)

    /** True when the intent was a theme link (consumed). */
    fun from(intent: Intent?): Boolean {
        if (intent?.action != Intent.ACTION_VIEW) return false
        val url = intent.dataString ?: return false
        if (!uniffi.cl_ffi.themeIsOpenedUrl(url)) return false
        // The fragment is the theme. An unreadable one still opens the page, which shows the error.
        pending = uniffi.cl_ffi.themeCodeFromOpenedUrl(url) ?: Uri.decode(url.substringAfter('#', "")).ifEmpty { url }
        return true
    }
}

/** Shows [ThemeLinks.pending] as the import page (signed in only: the library needs the account). */
@Composable
internal fun ThemeLinkHost() {
    val code = ThemeLinks.pending
    chat.cipherline.nativeapp.design.PushPage(code, onBack = { ThemeLinks.pending = null }) { c ->
        ThemeImportPage(initial = c, fromLink = true, onDone = { ThemeLinks.pending = null })
    }
}
