package chat.cipherline.nativeapp.design

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp

/**
 * The design kit — a page-for-page mirror of the RN app's dev gallery (`app/(dev)/gallery.tsx`),
 * so the same page can be screenshotted on both and compared side by side.
 */
@Composable
fun GalleryScreen(initialPage: String = "foundations", onSelfTest: () -> Unit) {
    var page by rememberSaveable { mutableStateOf(initialPage) }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Design kit", "v1.0 · every primitive, every state")
        Box(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = Cl.Spacing.md.dp, vertical = Cl.Spacing.sm.dp)) {
            ClSegmented(
                page, { page = it },
                listOf(ClOption("foundations", "Foundations"), ClOption("buttons", "Buttons"), ClOption("controls", "Controls"), ClOption("content", "Content")),
            )
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border))
        key(page) {
            Column(
                Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(Cl.Spacing.lg.dp).padding(bottom = 96.dp).navigationBarsPadding(),
                verticalArrangement = Arrangement.spacedBy(Cl.Spacing.xxl.dp),
            ) {
                when (page) {
                    "foundations" -> FoundationsPage(onSelfTest)
                    "buttons" -> ButtonsPage()
                    "controls" -> ControlsPage()
                    "content" -> ContentPage()
                }
            }
        }
    }
}

@Composable
private fun Section(title: String, note: String? = null, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(Cl.Spacing.sm.dp)) {
        ClSectionLabel(title, ClTone.Accent, padded = false)
        if (note != null) ClText(note, Cl.Roles.caption, ClTone.Tertiary)
        Column(verticalArrangement = Arrangement.spacedBy(Cl.Spacing.md.dp)) { content() }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Row(content: @Composable () -> Unit) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(Cl.Spacing.md.dp), verticalArrangement = Arrangement.spacedBy(Cl.Spacing.md.dp), itemVerticalAlignment = Alignment.CenterVertically) { content() }
}

@Composable
private fun Cell(label: String, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        content()
        ClText(label, Cl.Roles.monoSm, ClTone.Tertiary, maxLines = 1)
    }
}

@Composable
private fun Swatch(name: String, value: Color, hex: String, dark: Boolean = false) {
    Column(Modifier.width(96.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Box(Modifier.size(96.dp, 40.dp).background(value, RoundedCornerShape(Cl.Radii.md.dp)).then(if (dark) Modifier.border(1.dp, Cl.Colors.border, RoundedCornerShape(Cl.Radii.md.dp)) else Modifier))
        ClText(name, Cl.Roles.monoSm, ClTone.Secondary, maxLines = 1)
        ClText(hex, Cl.Roles.monoSm, ClTone.Tertiary, maxLines = 1)
    }
}

@Composable
private fun FoundationsPage(onSelfTest: () -> Unit) {
    Section("On-device self-tests") {
        Row { ClButton("Crypto self-test", onSelfTest, size = ClButtonSize.Sm) }
    }
    Section("Colour — the deep", "Dark → light. Depth comes from these steps and hairline sheets, not drop shadows.") {
        Row {
            Swatch("abyss", Cl.Colors.abyss, "#0B0F1E", true); Swatch("sink", Cl.Colors.sink, "#0A1120", true); Swatch("deep", Cl.Colors.deep, "#131A30", true)
            Swatch("surface", Cl.Colors.surface, "#1C2542"); Swatch("raise", Cl.Colors.raise, "#243056"); Swatch("border", Cl.Colors.border, "#2A3558")
        }
    }
    Section("Colour — meaning", "Lume = you & secure. Flash = others & careful. Never swapped.") {
        Row {
            Swatch("lume", Cl.Colors.lume, "#25E0C8"); Swatch("lume-press", Cl.Colors.lumePress, "#12B79F"); Swatch("lume-deep", Cl.Colors.lumeDeep, "#0E8F7C")
            Swatch("flash", Cl.Colors.flash, "#FF6B5E"); Swatch("flash-press", Cl.Colors.flashPress, "#D14A3F"); Swatch("flash-deep", Cl.Colors.flashDeep, "#B23A30")
            Swatch("glow", Cl.Colors.glow, "#FFC94D"); Swatch("ok", Cl.Colors.ok, "#4ADE80"); Swatch("text", Cl.Colors.text, "#F4F7FF")
        }
    }
    Section("Type") {
        ClText("Display — Fredoka 24", Cl.Roles.display)
        ClText("Title — Fredoka 21", Cl.Roles.title)
        ClText("Body — Nunito 15. Every message is end-to-end encrypted.", Cl.Roles.body)
        ClText("Label — Nunito 800", Cl.Roles.label)
        ClText("Caption — Nunito 12.5", Cl.Roles.caption, ClTone.Tertiary)
        ClText("mono — 0x25E0C8 · 12:04", Cl.Roles.mono, ClTone.Secondary)
    }
}

@Composable
private fun ButtonsPage() {
    var agree by remember { mutableStateOf(false) }
    var muted by remember { mutableStateOf(false) }
    var loading by remember { mutableStateOf(false) }
    Section("Variants", "Only primaries get the sheet stack. Press: seat −2 + bulge; release: crush & bloom.") {
        for (v in listOf(ClButtonVariant.Primary, ClButtonVariant.Danger, ClButtonVariant.Ok, ClButtonVariant.Ghost, ClButtonVariant.Link)) {
            Row {
                ClButton(v.name.lowercase(), {}, variant = v)
                ClButton("disabled", {}, variant = v, enabled = false)
            }
        }
    }
    Section("Hero — ceremony only", "Shine sweeps every 6.5 s; each press throws more confetti (10 → 26), then settles.") {
        Box(Modifier.fillMaxWidth().padding(top = 70.dp), contentAlignment = Alignment.Center) { ClButton("Create server", {}, variant = ClButtonVariant.Hero) }
    }
    Section("Sizes") {
        Row { for (s in ClButtonSize.entries) ClButton(s.name.lowercase(), {}, size = s) }
        Row { for (s in ClButtonSize.entries) ClButton("ghost ${s.name.lowercase()}", {}, size = s, variant = ClButtonVariant.Ghost) }
        ClButton("Full width", {}, fullWidth = true)
    }
    Section("Icons & meaning-animations", "Press: the plane flies, the handset hangs up, the can shakes, the star twists. Spam never restarts them.") {
        Row {
            Cell("send") { ClButton(null, {}, icon = ClIcons.Send, iconOnly = true, contentDescription = "Send") }
            Cell("leave") { ClButton(null, {}, variant = ClButtonVariant.Danger, icon = ClIcons.PhoneHangUp, iconOnly = true, contentDescription = "Leave call") }
            Cell("trash") { ClButton(null, {}, variant = ClButtonVariant.Ghost, icon = ClIcons.Trash, iconOnly = true, contentDescription = "Delete") }
            Cell("star") { ClButton(null, {}, icon = ClIcons.Star, iconOnly = true, contentDescription = "Favourite") }
            Cell("sm") { ClButton(null, {}, size = ClButtonSize.Sm, icon = ClIcons.Plus, iconOnly = true, contentDescription = "Add") }
        }
        Row {
            ClButton("Send", {}, icon = ClIcons.Send)
            ClButton("Archive", {}, variant = ClButtonVariant.Ghost, icon = ClIcons.Archive)
        }
    }
    Section("Mute toggles", "The slash draws itself. Flip mute 5× in 2.5 s: the mic gets dizzy (once per session).") {
        Row {
            Cell(if (muted) "muted" else "live") {
                ClButton(null, { muted = !muted }, variant = if (muted) ClButtonVariant.Danger else ClButtonVariant.Ghost, icon = if (muted) ClIcons.MicOff else ClIcons.Mic, iconOnly = true, contentDescription = if (muted) "Unmute" else "Mute")
            }
        }
    }
    Section("Disabled → wake pop", "Sea glass, smashed in. Tick the box: it pops awake while the colour floods back. Poke it disabled 3×.") {
        ClCheckbox(agree, { agree = it }, label = "I understand my recovery key is the only way back in")
        Row {
            ClButton("Continue", {}, enabled = agree)
            ClButton("Delete account", {}, variant = ClButtonVariant.Danger, enabled = agree)
        }
    }
    Section("Loading", "Typing dots; the sheets breathe.") {
        Row {
            ClButton("Encrypt", { loading = true }, loading = loading)
            ClButton("Stop", { loading = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            ClButton("x", {}, loading = true)
        }
    }
    Section("Icon buttons (IconBtn)", "44 × 44, scale .9 on the spring.") {
        Row {
            ClIconButton(ClIcons.Back, {}, "Back")
            ClIconButton(ClIcons.Search, {}, "Search")
            ClIconButton(ClIcons.Plus, {}, "New message", tone = Cl.Colors.lume, strokeWidth = 2.4f)
            ClIconButton(ClIcons.Calls, {}, "Call")
            ClIconButton(ClIcons.MoreVertical, {}, "More")
            ClIconButton(ClIcons.Mic, {}, "Mic on", active = true)
            ClIconButton(ClIcons.PhoneHangUp, {}, "Hang up", variant = ClIconButtonVariant.Danger, active = true)
            ClIconButton(ClIcons.Settings, {}, "Settings", enabled = false)
        }
        ClText("plain · tone · active · danger · disabled", Cl.Roles.caption, ClTone.Tertiary)
    }
}

@Composable
private fun ControlsPage() {
    var a by remember { mutableStateOf(true) }
    var b by remember { mutableStateOf(false) }
    var c1 by remember { mutableStateOf(true) }
    var c2 by remember { mutableStateOf(false) }
    var radio by remember { mutableStateOf("all") }
    var seg by remember { mutableStateOf("channels") }
    var seg2 by remember { mutableStateOf("online") }
    var name by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("12") }
    var secret by remember { mutableStateOf("correct horse battery staple") }
    var query by remember { mutableStateOf("") }
    Section("Toggles", "Knob spring-slides; squishes ×.85 while held. Flip one 6× in 3 s.") {
        ClToggle(a, { a = it }, label = "Read receipts", description = "Tell people when you've read their messages")
        ClToggle(b, { b = it }, label = "Show message previews")
        ClToggle(true, {}, label = "Disabled, on", enabled = false)
    }
    Section("Checkboxes", "The button at 22 pt; the check draws itself.") {
        ClCheckbox(c1, { c1 = it }, label = "Back up attachments")
        ClCheckbox(c2, { c2 = it }, label = "Include call history")
        ClCheckbox(false, {}, label = "Some of these", indeterminate = true)
    }
    Section("Radios", "The dot springs in.") {
        ClRadioGroup(radio, { radio = it }, listOf(ClOption("all", "All messages"), ClOption("mentions", "@mentions only"), ClOption("nothing", "Nothing")), mapOf("nothing" to "You can still see the badge."))
    }
    Section("Segmented", "Lume indicator slides with a mild bounce. Re-measures snap; only a new selection animates.") {
        ClSegmented(seg, { seg = it }, listOf(ClOption("channels", "Channels"), ClOption("calls", "Calls")))
        ClSegmented(seg2, { seg2 = it }, listOf(ClOption("all", "All"), ClOption("online", "Online"), ClOption("pending", "Pending", count = 2)))
    }
    Section("Inputs", "Focus inhales a soft lume glow; errors shake; the lume note is the egg slot.") {
        ClInput(name, { name = it }, label = "Display name", placeholder = "What should people call you?", helper = "Shown to everyone you talk to.")
        ClInput(code, { code = it }, label = "Verification code", error = if (code.isNotEmpty() && code.length < 6) "Six digits." else null, keyboard = KeyboardType.NumberPassword)
        ClInput(secret, { secret = it }, label = "Passphrase", secure = true)
        ClInput("read-only", {}, label = "Disabled", enabled = false)
    }
    Section("Search", "Try \"password\", \"secrets\", \"keys\" — or \"cuttlefish\".") {
        ClSearchField(query, { query = it }, "Search people, groups, messages")
        ClSearchField("", {}, "Read-only entry (opens search)", onClick = {})
    }
    Section("Row of controls") {
        Row {
            ClToggle(a, { a = it })
            ClCheckbox(c1, { c1 = it })
        }
    }
}

private data class Dm(val id: String, val name: String, val presence: ClPresence, val preview: String, val time: String, val unread: Int)

@Composable
private fun ContentPage() {
    var badge by remember { mutableIntStateOf(3) }
    var active by remember { mutableStateOf("worklt") }
    Section("Avatars", "Tones: lume = you; flash / raise / surface = others. Poke one: online bounces, dnd shakes no.") {
        Row { for (t in listOf("lume", "flash", "raise", "surface")) Cell(t) { ClAvatar(t, if (t == "lume") "dawson" else "Tatakai", 42.dp) } }
        Row {
            for ((label, p) in listOf("online" to ClPresence.Online, "idle" to ClPresence.Away, "dnd" to ClPresence.Dnd, "off" to ClPresence.Offline)) {
                Cell(label) { ClAvatar("p-$label", "workLT", 42.dp, status = p) }
            }
            Cell("you") { ClAvatar("me", "dawson", 42.dp, status = ClPresence.Online, isSelf = true) }
        }
        Row { for (s in listOf(24, 34, 36, 42, 58, 72)) Cell("$s") { ClAvatar("size", "Jason", s.dp, status = ClPresence.Online) } }
    }
    Section("Badges, roles, chips", "Pops per update; crossing 99+ jiggles once.") {
        Row {
            ClBadge(badge); ClBadge(badge, ClBadgeTone.Warm); ClBadge(badge, ClBadgeTone.Accent); ClBadge(0, dot = true)
            ClButton("+1", { badge++ }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
            ClButton("99+", { badge = 120 }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
            ClButton("reset", { badge = 3 }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
        }
        Row { ClChip("Encrypted", ClChipTone.Accent); ClChip("Beta", ClChipTone.Warm) }
    }
    Section("Typing") { Row { ClTypingDots(Cl.Colors.lume) } }
    Section("Rows (the prototype Row)", "Press: surface wash + .985. Long-press = the desktop's right-click.") {
        val dms = listOf(
            Dm("tatakai", "Tatakai", ClPresence.Offline, "got the alpha build", "7:47 PM", 0),
            Dm("worklt", "workLT", ClPresence.Online, "whats good", "5:31 PM", 2),
            Dm("zalais", "zalais", ClPresence.Online, "Sent an attachment", "4:02 PM", 0),
            Dm("jason", "Jason", ClPresence.Away, "reopening. it winked at me", "Tue", 0),
        )
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(Cl.Radii.xl.dp)).background(Cl.Colors.deep).border(1.dp, Cl.Colors.border, RoundedCornerShape(Cl.Radii.xl.dp))) {
            ClSectionLabel("Direct messages")
            for (d in dms) {
                ClListRow(
                    d.name, subtitle = d.preview, meta = d.time, badge = d.unread, active = active == d.id, chevron = false,
                    dim = d.presence == ClPresence.Offline && d.unread == 0,
                    leading = { ClAvatar(d.id, d.name, 42.dp, status = d.presence, surface = if (active == d.id) Cl.Colors.surface else Cl.Colors.deep) },
                    onClick = { active = d.id },
                )
            }
            ClSectionLabel("Channels")
            ClListRow("general", compact = true, displayTitle = true, badge = 4, chevron = false, leading = { ClIcon(ClIcons.Channel, 18.dp, Cl.Colors.faint) }, onClick = {})
            ClListRow("Bugs and Issues", compact = true, displayTitle = true, chevron = false, leading = { ClIcon(ClIcons.DsBug, 18.dp, Cl.Colors.faint) }, onClick = {})
            ClListRow("Notifications", subtitle = "All messages", onClick = {})
            ClListRow("Sign out of this device", destructive = true, onClick = {})
        }
    }
    Section("Dividers & labels") {
        ClDivider("New messages")
        ClDivider()
    }
    Section("Empty state") {
        ClEmptyState(
            "Your circle is quiet for now",
            "Add people you trust. Every message is end-to-end encrypted — just you and them.",
            action = { ClButton("Add a friend", {}) },
        )
    }
}
