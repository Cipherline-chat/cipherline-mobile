package chat.cipherline.nativeapp.share

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSearchField
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.rn
import chat.cipherline.nativeapp.ui.ServerIconImage
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.cl_ffi.ShareTargetFfi

/**
 * share-redo: the share sheet. A tall card over the app you are sharing from (that app stays visible, dimmed, above it):
 * what is being shared on top, an optional message, then every place you can send to (Recent · Chats · each server's channels) with
 * search and up to five picks, and Send at the bottom within thumb reach. Sending swaps the list for each destination's progress; when
 * everything is out the card says so and closes by itself, back to the app you came from.
 */
@Composable
fun ShareSheet(c: ShareController, onClose: () -> Unit, onOpenApp: () -> Unit, onOpenChat: (String) -> Unit) {
    val reduce = LocalReduceMotion.current
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    val slide = remember { Animatable(1f) }
    val dim = remember { Animatable(0f) }
    LaunchedEffect(Unit) {
        if (reduce) { slide.snapTo(0f); dim.snapTo(1f) } else {
            launch { dim.animateTo(1f, tween(Cl.Timings.viewEnter.toInt())) }
            slide.animateTo(0f, chat.cipherline.nativeapp.design.clSpring())
        }
    }
    fun close(then: () -> Unit) {
        scope.launch {
            if (!reduce) { launch { dim.animateTo(0f, tween(180)) }; slide.animateTo(1f, tween(220)) }
            then()
        }
    }
    val busy = c.sends.isNotEmpty() && !c.sent && c.overall == ShareCopy.Overall.Sending
    BackHandler { if (!busy) close(onClose) }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val h = constraints.maxHeight.toFloat()
        // The scrim: the app you came from, dimmed. A tap closes only while nothing was picked or typed (never loses work by accident).
        Box(Modifier.fillMaxSize().graphicsLayer { alpha = dim.value }.background(Color.Black.copy(alpha = 0.55f))
            .clickable(remember { MutableInteractionSource() }, null) { if (c.picked.isEmpty() && c.sends.isEmpty() && (c.textOnly || c.message.isBlank())) close(onClose) })
        Column(
            Modifier.fillMaxSize()
                .windowInsetsPadding(WindowInsets.statusBars).padding(top = 14.dp)
                .graphicsLayer { translationY = slide.value * h }
                .clip(RoundedCornerShape(topStart = Cl.Radii.sheet.dp + 6.dp, topEnd = Cl.Radii.sheet.dp + 6.dp))
                .background(Cl.Colors.deep)
                .border(1.dp, Cl.Colors.border, RoundedCornerShape(topStart = Cl.Radii.sheet.dp + 6.dp, topEnd = Cl.Radii.sheet.dp + 6.dp))
                .clickable(remember { MutableInteractionSource() }, null) {}
                .imePadding(),
        ) {
            // Grabber + header.
            Box(Modifier.fillMaxWidth().padding(top = 8.dp), contentAlignment = Alignment.Center) {
                Box(Modifier.size(36.dp, 4.dp).background(Cl.Colors.border, CircleShape))
            }
            Row(Modifier.fillMaxWidth().padding(start = 6.dp, end = 16.dp, top = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                // Hidden (not removed) while sending, so the title does not shift.
                ClIconButton(ClIcons.Close, { if (!busy) close(onClose) }, if (c.sent) "Done" else "Cancel", modifier = Modifier.graphicsLayer { alpha = if (busy) 0f else 1f }, enabled = !busy)
                ClText(ShareCopy.TITLE, Cl.Roles.modalTitle, modifier = Modifier.weight(1f).semantics { heading() }, maxLines = 1)
                if (c.gate == ShareGate.Ready && c.sends.isEmpty() && c.picked.isNotEmpty())
                    ClText("${c.picked.size}/${c.max}", Cl.Roles.rowMeta, ClTone.Secondary, modifier = Modifier.semantics { contentDescription = "${c.picked.size} of ${c.max} picked" })
            }
            when (c.gate) {
                ShareGate.Loading -> Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) { ClText("Opening Cipherline…", Cl.Roles.bodySm, ClTone.Secondary) }
                ShareGate.SignedOut -> GateState(ClIcons.Lock, ShareCopy.SIGNED_OUT_TITLE, ShareCopy.SIGNED_OUT_BODY, "Open Cipherline", onOpenApp, { close(onClose) })
                ShareGate.Storage -> GateState(ClIcons.Storage, ShareCopy.STORAGE_TITLE, ShareCopy.STORAGE_BODY, "Open Cipherline", onOpenApp, { close(onClose) })
                ShareGate.Setup -> GateState(ClIcons.Settings, ShareCopy.SETUP_TITLE, ShareCopy.SETUP_BODY, "Open Cipherline", onOpenApp, { close(onClose) })
                ShareGate.Ready -> ReadyBody(c, onDone = { close(onClose) }, onOpenChat = { id -> close { onOpenChat(id) } }, onBackground = { c.finishInBackground(); close(onClose) })
            }
        }
    }
}

@Composable
private fun androidx.compose.foundation.layout.ColumnScope.GateState(icon: ClIconData, title: String, body: String, action: String, onAction: () -> Unit, onCancel: () -> Unit) {
    Column(Modifier.fillMaxWidth().weight(1f).padding(horizontal = 28.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.size(64.dp).background(Cl.Colors.surface, CircleShape), contentAlignment = Alignment.Center) { ClIcon(icon, 28.dp, Cl.Colors.lume) }
        Spacer(Modifier.height(16.dp))
        ClText(title, Cl.Roles.title, align = androidx.compose.ui.text.style.TextAlign.Center)
        Spacer(Modifier.height(8.dp))
        ClText(body, Cl.Roles.body, ClTone.Secondary, align = androidx.compose.ui.text.style.TextAlign.Center)
    }
    Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        ClButton(action, onAction, fullWidth = true, modifier = Modifier.fillMaxWidth())
        ClButton("Not now", onCancel, variant = ClButtonVariant.Ghost, fullWidth = true, modifier = Modifier.fillMaxWidth())
    }
}

@Composable
private fun androidx.compose.foundation.layout.ColumnScope.ReadyBody(c: ShareController, onDone: () -> Unit, onOpenChat: (String) -> Unit, onBackground: () -> Unit) {
    val sending = c.sends.isNotEmpty()
    // Everything sent: say so, then go back to where you were.
    LaunchedEffect(c.sent) { if (c.sent) { delay(1_700); onDone() } }
    if (!sending) {
        // While you search, the preview and the message step aside so the results have the room (the keyboard takes half the screen).
        var searchFocused by remember { mutableStateOf(false) }
        @OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
        val searching = searchFocused && WindowInsets.isImeVisible
        AnimatedVisibility(!searching, enter = androidx.compose.animation.expandVertically() + fadeIn(), exit = androidx.compose.animation.shrinkVertically() + fadeOut()) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Preview(c)
                MessageField(c)
            }
        }
        Box(Modifier.padding(horizontal = 16.dp).onFocusChanged { searchFocused = it.hasFocus }) {
            ClSearchField(c.query, { c.query = it }, ShareCopy.SEARCH_HINT, clearable = true)
        }
        LaunchedEffect(c.query) { delay(120); c.reload() }
        c.notice?.let { n ->
            LaunchedEffect(n) { delay(3_200); if (c.notice == n) c.notice = null }
            ClText(n, Cl.Roles.caption, ClTone.Careful, modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp).semantics { liveRegion = LiveRegionMode.Polite })
        }
        Destinations(c, Modifier.weight(1f))
        BottomBar {
            // The picks sit with Send (thumb reach), so the list never jumps under your finger when the first one is made.
            if (c.picked.isNotEmpty()) PickedRow(c)
            ClButton(ShareCopy.sendLabel(c.picked.size), { c.send() }, enabled = c.canSend, fullWidth = true, icon = ClIcons.Send, modifier = Modifier.fillMaxWidth())
            if (c.hasFiles && !c.prepared && c.picked.isNotEmpty()) ClText("Getting your files ready…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 6.dp).align(Alignment.CenterHorizontally))
        }
    } else {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) { Preview(c, compact = true) }
        SendingList(c, Modifier.weight(1f))
        SendingBar(c, onDone, onOpenChat, onBackground)
    }
}

@Composable
private fun BottomBar(content: @Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxWidth().background(Cl.Colors.deep).border(0.5.dp, Cl.Colors.border.copy(alpha = 0.6f)).navigationBarsPadding().padding(horizontal = 16.dp, vertical = 12.dp), content = content)
}

// ── what is being shared ─────────────────────────────────────────────────────────────────

@Composable
private fun Preview(c: ShareController, compact: Boolean = false) {
    val shape = RoundedCornerShape(Cl.Radii.lg.dp)
    Column(Modifier.fillMaxWidth().background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (c.hasFiles) {
            if (!c.itemsLoaded) { ClText("Loading…", Cl.Roles.bodySm, ClTone.Tertiary); return@Column }
            val media = c.items.filter { it.kind != ShareCopy.Kind.File }
            if (media.isNotEmpty() && !compact) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    val shown = media.take(4)
                    shown.forEachIndexed { i, it ->
                        val more = if (i == shown.lastIndex) media.size - shown.size else 0
                        Thumb(it, more)
                    }
                }
            }
            val single = c.items.singleOrNull()
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (media.isEmpty() || compact) Box(Modifier.size(36.dp).background(Cl.Colors.raise, RoundedCornerShape(10.dp)), contentAlignment = Alignment.Center) {
                    ClIcon(if (media.isNotEmpty()) ClIcons.Image else ClIcons.File, 18.dp, Cl.Colors.lume)
                }
                ClText(ShareCopy.summary(c.items.map { it.kind to it.size }, single?.name), Cl.Roles.bodyStrong, maxLines = 2, modifier = Modifier.weight(1f))
            }
            c.limitNote?.let { n ->
                Row(Modifier.fillMaxWidth().background(Cl.Colors.flashTint, RoundedCornerShape(10.dp)).padding(10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClIcon(ClIcons.Warning, 16.dp, Cl.Colors.flash)
                    Column(Modifier.weight(1f)) {
                        ClText(n, Cl.Roles.bodySm, ClTone.Careful)
                        if (c.upgrade) ClText("Files up to 100 MB.", Cl.Roles.caption, ClTone.Secondary)   // the limit that applies (core FREE_UPLOAD_BYTES); no upsell
                    }
                }
            }
        } else {
            val text = c.input.text.orEmpty()
            val link = ShareCopy.firstLink(text)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(Modifier.size(36.dp).background(Cl.Colors.raise, RoundedCornerShape(10.dp)), contentAlignment = Alignment.Center) {
                    ClIcon(if (link != null) ClIcons.DsLink else ClIcons.FileText, 18.dp, Cl.Colors.lume)
                }
                Column(Modifier.weight(1f)) {
                    if (link != null) {
                        ClText(ShareCopy.host(link), Cl.Roles.bodyStrong, maxLines = 1)
                        ClText(link, Cl.Roles.caption, ClTone.Secondary, maxLines = if (compact) 1 else 2)
                    } else {
                        ClText("Text", Cl.Roles.bodyStrong, maxLines = 1)
                        ClText(text, Cl.Roles.caption, ClTone.Secondary, maxLines = if (compact) 1 else 2)
                    }
                }
            }
        }
    }
}

@Composable
private fun Thumb(it: ShareItem, more: Int) {
    val shape = RoundedCornerShape(12.dp)
    Box(Modifier.size(64.dp).clip(shape).background(Cl.Colors.raise).semantics { contentDescription = it.name }) {
        it.thumb?.let { b -> Image(b.asImageBitmap(), null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
        if (it.kind == ShareCopy.Kind.Video) Box(Modifier.align(Alignment.Center).size(24.dp).background(Color.Black.copy(alpha = 0.55f), CircleShape), contentAlignment = Alignment.Center) {
            ClIcon(ClIcons.Video, 13.dp, Color.White)
        }
        if (more > 0) Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.55f)), contentAlignment = Alignment.Center) {
            ClText("+$more", Cl.Roles.labelLg, color = Color.White)
        }
    }
}

@Composable
private fun MessageField(c: ShareController) {
    var focused by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(Cl.Radii.input.dp)
    val hint = if (c.textOnly) "Message" else ShareCopy.MESSAGE_HINT
    Box(
        Modifier.fillMaxWidth().background(Cl.Colors.surface, shape).border(1.5.dp, if (focused) Cl.Colors.lume else Cl.Colors.border, shape)
            .heightIn(min = 46.dp).padding(horizontal = 14.dp, vertical = 12.dp),
    ) {
        if (c.message.isEmpty()) ClText(hint, Cl.Roles.fieldInput, ClTone.Tertiary)
        BasicTextField(
            c.message, { c.message = it.take(4000) },
            textStyle = Cl.Roles.fieldInput.rn().copy(color = Cl.Colors.text),
            cursorBrush = SolidColor(Cl.Colors.lume), maxLines = 4,
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
            modifier = Modifier.fillMaxWidth().semantics { contentDescription = hint }.onFocusChanged { focused = it.isFocused },
        )
    }
}


// ── destinations ─────────────────────────────────────────────────────────────────────────

@Composable
private fun PickedRow(c: ShareController) {
    LazyRow(Modifier.fillMaxWidth().padding(bottom = 10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        items(c.picked.toList(), key = { it.id }) { t ->
            val label = ShareCopy.place(t.title, t.kind == "channel")
            Row(
                Modifier.clip(CircleShape).background(Cl.Colors.lumeTint).border(1.dp, Cl.Colors.lume.copy(alpha = 0.5f), CircleShape)
                    .clickable(onClickLabel = "Remove $label") { c.toggle(t) }.padding(start = 4.dp, end = 10.dp, top = 4.dp, bottom = 4.dp).heightIn(min = 32.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                TargetAvatar(t, 24.dp)
                ClText(label, Cl.Roles.labelSm, ClTone.Accent, maxLines = 1)
                ClIcon(ClIcons.Close, 12.dp, Cl.Colors.lume)
            }
        }
    }
}

@Composable
private fun Destinations(c: ShareController, modifier: Modifier) {
    val t = c.targets
    val list = rememberLazyListState()
    LazyColumn(modifier.fillMaxWidth(), state = list, contentPadding = androidx.compose.foundation.layout.PaddingValues(start = 8.dp, end = 8.dp, top = 6.dp, bottom = 12.dp)) {
        if (t == null) { item { ClText("Loading your chats…", Cl.Roles.bodySm, ClTone.Tertiary, modifier = Modifier.padding(16.dp)) }; return@LazyColumn }
        val empty = t.recent.isEmpty() && t.chats.isEmpty() && t.servers.isEmpty()
        if (empty) {
            item {
                Column(Modifier.fillMaxWidth().padding(28.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    ClText(if (c.query.isNotBlank()) ShareCopy.noMatch(c.query) else if (c.refreshing) "Loading your chats…" else ShareCopy.NO_PLACES, Cl.Roles.bodySm, ClTone.Secondary, align = androidx.compose.ui.text.style.TextAlign.Center)
                }
            }
            return@LazyColumn
        }
        if (t.recent.isNotEmpty()) {
            item(key = "h-recent") { Section("Recent") }
            items(t.recent, key = { "r-" + it.id }) { TargetRow(c, it, showServer = true) }
        }
        if (t.chats.isNotEmpty()) {
            item(key = "h-chats") { Section(if (c.query.isBlank()) "Chats" else "Chats") }
            items(t.chats, key = { "c-" + it.id }) { TargetRow(c, it, showServer = false) }
        }
        for (s in t.servers) {
            item(key = "h-" + s.serverId) {
                Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = 18.dp, bottom = 6.dp).semantics(mergeDescendants = true) { heading() }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ServerIconImage(s.serverId, s.name, s.iconAttachment, 20.dp, 6.dp)
                    ClText(s.name, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, maxLines = 1)
                }
            }
            items(s.channels, key = { "s-" + s.serverId + it.id }) { TargetRow(c, it, showServer = false) }
        }
        if (c.refreshing && t.servers.isEmpty() && c.query.isBlank()) item { ClText("Loading your servers…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(16.dp)) }
    }
}

@Composable
private fun Section(title: String) {
    ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 12.dp, top = 14.dp, bottom = 6.dp).semantics { heading() })
}

@Composable
private fun TargetAvatar(t: ShareTargetFfi, size: androidx.compose.ui.unit.Dp) {
    when (t.kind) {
        "channel" -> Box(Modifier.size(size)) {
            ServerIconImage(t.serverId ?: t.id, t.serverName ?: t.title, t.serverIcon, size, (size.value * 0.28f).dp)
            Box(Modifier.align(Alignment.BottomEnd).offset(3.dp, 3.dp).size(size * 0.5f).background(Cl.Colors.deep, CircleShape).padding(1.5.dp).background(Cl.Colors.raise, CircleShape), contentAlignment = Alignment.Center) {
                ClIcon(ClIcons.DsHash, size * 0.3f, Cl.Colors.text)
            }
        }
        else -> ClAvatar(t.otherUserId ?: t.id, t.title, size, isSelf = false)
    }
}

@Composable
private fun TargetRow(c: ShareController, t: ShareTargetFfi, showServer: Boolean) {
    val on = c.picked.any { it.id == t.id }
    val channel = t.kind == "channel"
    val title = ShareCopy.place(t.title, channel)
    val sub = when (t.kind) {
        "channel" -> if (showServer) t.serverName else null
        "group" -> "Group"
        "self" -> "Notes to self"
        else -> null
    }
    val full = c.picked.size >= c.max && !on
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(Cl.Radii.row.dp))
            .background(if (on) Cl.Colors.lumeTint else Color.Transparent)
            .toggleable(on, role = Role.Checkbox) { c.toggle(t) }
            .semantics { stateDescription = if (on) "Picked" else if (full) "Limit reached" else "Not picked" }
            .heightIn(min = 60.dp).padding(horizontal = 10.dp, vertical = 8.dp)
            .graphicsLayer { alpha = if (full) 0.55f else 1f },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        TargetAvatar(t, 40.dp)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText(title, Cl.Roles.rowTitle, if (on) ClTone.Accent else ClTone.Body, maxLines = 1)
            if (sub != null) ClText(sub, Cl.Roles.rowSub, ClTone.Tertiary, maxLines = 1)
        }
        PickMark(on)
    }
}

@Composable
private fun PickMark(on: Boolean) {
    Box(
        Modifier.size(24.dp).clip(CircleShape)
            .background(if (on) Cl.Colors.lume else Color.Transparent)
            .border(2.dp, if (on) Cl.Colors.lume else Cl.Colors.faint, CircleShape),
        contentAlignment = Alignment.Center,
    ) { if (on) ClIcon(ClIcons.Check, 14.dp, Cl.Colors.onLume, strokeWidth = 3f) }
}

// ── sending ──────────────────────────────────────────────────────────────────────────────

@Composable
private fun SendingList(c: ShareController, modifier: Modifier) {
    Column(modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        AnimatedVisibility(c.sent, enter = fadeIn(), exit = fadeOut()) {
            Column(Modifier.fillMaxWidth().padding(vertical = 18.dp).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }, horizontalAlignment = Alignment.CenterHorizontally) {
                Box(Modifier.size(64.dp).background(Cl.Colors.lume, CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Check, 32.dp, Cl.Colors.onLume, strokeWidth = 3.2f) }
                Spacer(Modifier.height(12.dp))
                ClText(ShareCopy.sentTitle(c.sends.map { ShareCopy.place(it.target.title, it.target.kind == "channel") }), Cl.Roles.title, align = androidx.compose.ui.text.style.TextAlign.Center)
                ClText("End-to-end encrypted", Cl.Roles.caption, ClTone.Secondary)
            }
        }
        if (c.overall == ShareCopy.Overall.Waiting) ClText(ShareCopy.OFFLINE, Cl.Roles.bodySm, ClTone.Warm, modifier = Modifier.padding(bottom = 6.dp))
        for (s in c.sends) {
            val line = ShareCopy.rowStatus(s.statuses, s.progress, s.queueError)
            val failed = s.statuses.any { it == "failed" } || (s.queueError != null && s.ids.isEmpty())
            val done = !failed && s.statuses.isNotEmpty() && s.statuses.all { it == "sent" } && s.queueError == null
            Row(
                Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(Cl.Radii.row.dp)).padding(horizontal = 12.dp, vertical = 10.dp)
                    .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                TargetAvatar(s.target, 36.dp)
                Column(Modifier.weight(1f)) {
                    ClText(ShareCopy.place(s.target.title, s.target.kind == "channel"), Cl.Roles.rowTitle, maxLines = 1)
                    ClText(if (failed) (s.reason ?: s.queueError ?: line) else line, Cl.Roles.rowSub, if (failed) ClTone.Careful else if (done) ClTone.Accent else ClTone.Tertiary, maxLines = 2)
                    val p = s.progress
                    if (!done && !failed && p != null && p < 1f) Box(Modifier.padding(top = 6.dp).fillMaxWidth().height(3.dp).background(Cl.Colors.raise, CircleShape)) {
                        Box(Modifier.fillMaxWidth(p.coerceIn(0.02f, 1f)).height(3.dp).background(Cl.Colors.lume, CircleShape))
                    }
                }
                when {
                    done -> ClIcon(ClIcons.Check, 20.dp, Cl.Colors.lume, strokeWidth = 3f)
                    failed -> ClIcon(ClIcons.Error, 20.dp, Cl.Colors.flash)
                    else -> chat.cipherline.nativeapp.design.ClTypingDots(Cl.Colors.faint, 5.dp, 3.dp)
                }
            }
        }
    }
}

@Composable
private fun SendingBar(c: ShareController, onDone: () -> Unit, onOpenChat: (String) -> Unit, onBackground: () -> Unit) {
    // A slow share (a big video, a bad connection) offers to finish in the background after a moment.
    var slow by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { delay(3_500); slow = true }
    BottomBar {
        val first = c.sends.firstOrNull()?.target?.id
        when {
            c.sent -> Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (first != null) ClButton("Open chat", { onOpenChat(first) }, variant = ClButtonVariant.Ghost, modifier = Modifier.weight(1f), fullWidth = true)
                ClButton("Done", onDone, modifier = Modifier.weight(1f), fullWidth = true)
            }
            c.overall == ShareCopy.Overall.SomeFailed -> Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Close", onDone, variant = ClButtonVariant.Ghost, modifier = Modifier.weight(1f), fullWidth = true)
                ClButton("Retry", { c.retryFailed() }, icon = ClIcons.Refresh, modifier = Modifier.weight(1f), fullWidth = true)
            }
            c.overall == ShareCopy.Overall.Waiting || slow -> ClButton(if (c.overall == ShareCopy.Overall.Waiting) "Send when I’m back online" else ShareCopy.BACKGROUND, onBackground, variant = ClButtonVariant.Ghost, fullWidth = true, modifier = Modifier.fillMaxWidth())
            else -> ClButton("Sending…", {}, enabled = false, loading = true, fullWidth = true, modifier = Modifier.fillMaxWidth())
        }
    }
}
