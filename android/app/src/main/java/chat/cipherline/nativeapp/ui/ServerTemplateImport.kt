package chat.cipherline.nativeapp.ui

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.TemplateGroupFfi
import uniffi.cl_ffi.TemplatePreviewFfi

// "Import from a Discord template" in the create-server flow (desktop DiscordTemplateImport).
// Core: `cl-sync/src/server_template.rs`. The API fetches the template — this device never talks
// to Discord — and builds the whole server; here: paste link → preview → name (+ optional icon) → create.

private fun hex(c: String): Color? = runCatching { Color(android.graphics.Color.parseColor(c)) }.getOrNull()

@Composable
fun DiscordTemplateImportScreen(onBack: () -> Unit, onCreated: (String) -> Unit) {
    val scope = rememberCoroutineScope()
    val context = androidx.compose.ui.platform.LocalContext.current
    var link by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var preview by remember { mutableStateOf<TemplatePreviewFfi?>(null) }
    var name by remember { mutableStateOf("") }
    var showSkipped by remember { mutableStateOf(false) }
    var iconUri by remember { mutableStateOf<Uri?>(null) }
    val pickIcon = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { it?.let { u -> iconUri = u } }
    val page: @Composable () -> Unit = {
        Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).imePadding()) {
            ClTopBar("Import a Discord template", if (preview == null) "Channels, roles and permissions, ready to go" else "Review it, then create your server", onBack = { if (preview != null && !busy) { preview = null; error = null } else if (!busy) onBack() })
            val p = preview
            if (p == null) {
                AdminPage {
                    ClInput(link, { link = it.take(200); error = null }, label = "Discord template link", placeholder = "https://discord.new/…", error = error, enabled = !busy,
                        keyboard = androidx.compose.ui.text.input.KeyboardType.Uri)
                    ClText("We build the channels, categories, roles and permissions for you. Cipherline fetches the template itself, so your device never connects to Discord. Messages are never part of a template.", Cl.Roles.caption, ClTone.Tertiary)
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        ClButton("Back", onBack, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !busy)
                        ClButton(if (busy) "Fetching the template…" else "Preview template", {
                            if (!uniffi.cl_ffi.looksLikeTemplateLink(link)) { error = "Paste a Discord template link, like discord.new/abc123."; return@ClButton }
                            scope.launch {
                                busy = true; error = null
                                runCatching { Core.engine.previewDiscordTemplate(link.trim()) }
                                    .onSuccess { preview = it; name = it.serverName }
                                    .onFailure { error = it.adminMessage("Couldn’t read that template.") }
                                busy = false
                            }
                        }, size = ClButtonSize.Sm, enabled = link.isNotBlank() && !busy, loading = busy)
                    }
                }
            } else {
                AdminPage {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Box(Modifier.size(56.dp).clip(RoundedCornerShape(16.dp)).background(Cl.Colors.surface).clickable(enabled = !busy) { pickIcon.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }, contentAlignment = Alignment.Center) {
                            val bmp = remember(iconUri) { iconUri?.let { u -> runCatching { context.contentResolver.let { cr -> chat.cipherline.nativeapp.core.ImageGuard.decodeStream({ cr.openInputStream(u) }, 512) }?.asImageBitmap() }.getOrNull() } }
                            if (bmp != null) Image(bmp, "Server icon", Modifier.fillMaxSize(), contentScale = ContentScale.Crop) else ClIcon(ClIcons.Image, 22.dp, Cl.Colors.faint)
                        }
                        Column(Modifier.weight(1f)) {
                            ClInput(name, { name = Core.engine.filterServerName(it); error = null }, label = "Server name", enabled = !busy, helper = "${name.length}/50")
                        }
                    }
                    if (iconUri != null) ClButton("Remove icon", { iconUri = null }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
                    else ClText("Tap the square to add an icon (optional).", Cl.Roles.caption, ClTone.Tertiary)
                    ClText("From Discord template ${p.templateName} · ${p.channelCount} channel${if (p.channelCount == 1u) "" else "s"} · ${p.roleCount} role${if (p.roleCount == 1u) "" else "s"}", Cl.Roles.caption, ClTone.Secondary)
                    if (p.text.isNotEmpty() || p.calls.isNotEmpty()) AdminCard {
                        TemplateTree("Text channels", p.text, false, p.text.flatMap { it.channels }.any { it.system })
                        TemplateTree("Calls", p.calls, true, false)
                    }
                    AdminCard("Roles") {
                        p.roles.forEach { r ->
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Box(Modifier.size(10.dp).background(hex(r.color) ?: Color.Transparent, CircleShape))
                                ClText(r.name, Cl.Roles.bodySm, color = hex(r.color))
                            }
                        }
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Box(Modifier.size(10.dp).background(Cl.Colors.faint, CircleShape)); ClText("@everyone", Cl.Roles.bodySm, ClTone.Secondary)
                        }
                        ClText("You’re the owner, above every role.", Cl.Roles.caption, ClTone.Tertiary)
                    }
                    p.warnings.forEach { w ->
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top, modifier = Modifier.fillMaxWidth().background(Cl.Colors.glow.copy(alpha = 0.12f), RoundedCornerShape(10.dp)).padding(10.dp)) {
                            ClIcon(ClIcons.Warning, 16.dp, Cl.Colors.glow); Box(Modifier.weight(1f)) { ClText(w, Cl.Roles.caption, ClTone.Secondary) }
                        }
                    }
                    if (p.skipped.isNotEmpty()) {
                        ClButton("What won’t be imported (${p.skipped.size})", { showSkipped = !showSkipped }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
                        if (showSkipped) p.skipped.forEach { s ->
                            Column { ClText(s.item, Cl.Roles.bodyStrong); ClText(s.reason, Cl.Roles.caption, ClTone.Tertiary) }
                        }
                    }
                    error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        ClButton("Use a different link", { preview = null; error = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !busy)
                        ClButton(if (busy) "Creating your server…" else "Create server", {
                            scope.launch {
                                busy = true; error = null
                                runCatching { Core.engine.importDiscordTemplate(p.code, name) }.onSuccess { id ->
                                    // The icon is a separate encrypted upload; the server exists either way.
                                    iconUri?.let { u -> runCatching { withContext(Dispatchers.IO) { Core.engine.setServerImage(id, "icon", croppedJpeg(context, u, 512 to 512), "image/jpeg") } }
                                        // Explicit images: a refused icon is said (desktop toast "Picture not used"); the server exists either way.
                                        .onFailure { e -> errText(e).takeIf { it == Explicit.copy.identityRefusal }?.let { InAppBanner.show("explicit-picture", Explicit.copy.pictureNotUsedTitle, it, null) } } }
                                    onCreated(id)
                                }.onFailure { error = it.adminMessage("Failed to create server") }
                                busy = false
                            }
                        }, size = ClButtonSize.Sm, enabled = name.trim().length >= 2 && !busy, loading = busy)
                    }
                }
            }
        }
    }
    if (chat.cipherline.nativeapp.design.LocalInPushPage.current) page()
    else Dialog(onDismissRequest = { if (!busy) onBack() }, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) { page() }
}

@Composable
private fun TemplateTree(title: String, groups: List<TemplateGroupFfi>, calls: Boolean, hasSystem: Boolean) {
    if (groups.isEmpty()) return
    ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
    groups.forEach { g ->
        if (g.category.isNotEmpty()) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp), modifier = Modifier.padding(top = 4.dp)) {
            ClText(g.category.uppercase(), Cl.Roles.caption, ClTone.Secondary, maxLines = 1)
            if (g.private) ClIcon(ClIcons.Lock, 11.dp, Cl.Colors.faint)
        }
        g.channels.forEach { c ->
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.padding(start = 6.dp)) {
                ClIcon(if (calls) ClIcons.Volume else ClIcons.Hash, 13.dp, Cl.Colors.faint)
                ClText(c.name, Cl.Roles.bodySm, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                if (c.private) ClIcon(ClIcons.Lock, 11.dp, Cl.Colors.faint)
                if (c.system) ClText("· system", Cl.Roles.caption, ClTone.Tertiary)
            }
        }
        if (g.channels.isEmpty()) ClText("(empty)", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 6.dp))
    }
}
