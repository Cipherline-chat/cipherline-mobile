package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClCheckbox
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClSearchField
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.launch
import uniffi.cl_ffi.ConversationFfi
import uniffi.cl_ffi.PersonFfi

// Desktop StartDMModal ("New message — Pick a friend to message.") and CreateGroupModal ("New
// group chat — Name it, add a photo, and pick who's in.", 199-pick cap, the group-of-two
// prompt). The group photo comes with the avatar work (encrypted, key broadcast to members).

private const val MAX_GROUP_PICKS = 200 - 1
private val GROUP_PLACEHOLDERS = listOf("e.g. The Cipherline Squad", "e.g. Secret Cuttlefish Society", "e.g. Operation Deep Blue", "e.g. The Encrypted Ones", "e.g. Just Between Us")
private val TWO_TITLES = listOf("That’s… a DM with extra steps.", "A group of two. Bold.", "Two people. In a group. Hm.")
private val TWO_BODIES = listOf(
    "A group of two is a DM in a trench coat. You and {name} already have a perfectly good one.",
    "Just you and {name}. A DM does that without anyone having to come up with a group name.",
    "Same two people, same encryption, one extra name to invent. Your call, though.",
)
/** Desktop shows the prompt until the user has insisted twice (GROUP_OF_TWO_INSIST_LIMIT). */
private var groupOfTwoShown = 0
private var groupOfTwoInsisted = 0

@Composable
private fun friendList(): Pair<List<PersonFfi>?, Boolean> {
    var list by remember { mutableStateOf(Core.engine.friends()?.accepted) }
    var failed by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { runCatching { Core.engine.refreshFriends() }.onSuccess { list = it.accepted; failed = false }.onFailure { failed = list == null } }
    return list?.sortedBy { it.username.lowercase() } to failed
}

@Composable
private fun PickerRow(p: PersonFfi, presence: Boolean = false, trailing: @Composable () -> Unit = {}, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(onClick = onClick).padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // Desktop StartDMModal's PeopleListbox shows presence; the group pickers (MemberPicker `plain`) do not.
        // Owner 2026-11-23: no rings in the DM picker (ClPresenceStyle.NoRings, the default for every list).
        if (presence) ClAvatar(p.userId, p.username, 36.dp, status = chat.cipherline.nativeapp.design.clPresenceOf(p.status), onMobile = p.onMobile, playing = p.game != null && p.status != "offline")
        else ClAvatar(p.userId, p.username, 36.dp)
        Column(Modifier.weight(1f)) {
            ClText(p.username, Cl.Roles.rowTitle, maxLines = 1)
            ClText(p.tag, Cl.Roles.rowMeta, ClTone.Tertiary, maxLines = 1)
        }
        trailing()
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NewMessageSheet(onDismiss: () -> Unit, onOpen: (ConversationFfi) -> Unit, onNewGroup: () -> Unit, onAddFriend: () -> Unit) {
    val scope = rememberCoroutineScope()
    val (friends, failed) = friendList()
    var search by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(horizontal = 16.dp).padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("New message", Cl.Roles.modalTitle)
            ClText("Pick a friend to message.", Cl.Roles.bodySm, ClTone.Secondary)
            ClSearchField(search, { search = it
                // Easter eggs (desktop StartDMModal): searching for the cuttlefish, or for yourself.
                val q = it.trim().lowercase()
                if (q == "cuttlefish") Eggs.found("cuttlefish") else if (q == "me" || q == "myself") Eggs.found("self-search")
            }, "Search friends", clearable = true)
            val shown = friends?.let { FriendPick.visible(it, search, emptySet(), { p -> p.userId }, { p -> listOf(p.username, p.tag) }) }
            when {
                friends == null && failed -> ClEmptyState("Couldn't load your friends", action = { ClButton("Try again", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) })
                friends == null -> ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary)
                friends.isEmpty() -> ClEmptyState("No friends yet", action = { ClButton("Add a friend", onAddFriend, size = ClButtonSize.Sm, icon = ClIcons.AddFriend) })
                shown.isNullOrEmpty() -> ClEmptyState(FriendPick.noMatch(search), action = { ClButton("Add a friend", onAddFriend, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.AddFriend) })
                else -> LazyColumn(Modifier.heightIn(max = 420.dp)) {
                    items(shown, key = { it.userId }) { p ->
                        PickerRow(p, presence = true) {
                            scope.launch {
                                runCatching { Core.engine.openDm(p.userId) }.onSuccess { onDismiss(); onOpen(it) }
                                    .onFailure { error = it.message?.removePrefix("Failed: ") ?: "Failed to start DM" }
                            }
                        }
                    }
                }
            }
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClButton("New group chat", onNewGroup, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, icon = ClIcons.Group)
                Box(Modifier.weight(1f))
                ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CreateGroupSheet(onDismiss: () -> Unit, onOpen: (ConversationFfi) -> Unit) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    val scope = rememberCoroutineScope()
    val (friends, failed) = friendList()
    val placeholder = remember { GROUP_PLACEHOLDERS.random() }
    var name by remember { mutableStateOf("") }
    var picked by remember { mutableStateOf(setOf<String>()) }
    var search by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var egg by remember { mutableStateOf<String?>(null) }
    var creating by remember { mutableStateOf(false) }
    var twoOf by remember { mutableStateOf<PersonFfi?>(null) }
    var photo by remember { mutableStateOf<ByteArray?>(null) }

    fun create(skipTwo: Boolean = false) {
        if (name.isBlank()) { error = "Group name is required"; return }
        if (picked.isEmpty()) { error = "Select at least one friend"; return }
        if (!skipTwo && picked.size == 1 && groupOfTwoInsisted < 2) {
            twoOf = friends?.firstOrNull { it.userId == picked.first() }
            if (twoOf != null) { Eggs.found("group-of-two"); return }
        }
        scope.launch {
            creating = true; error = null
            runCatching { GroupJoinCue.mineAt = System.currentTimeMillis(); Core.engine.createGroup(name.trim(), picked.toList()) }
                .onSuccess { g ->
                    // The group exists now: attach the photo. A failed photo never undoes the group (settable later).
                    photo?.let { b -> runCatching { Core.engine.setGroupImage(g.id, b) }.onSuccess { chat.cipherline.nativeapp.core.Avatars.refreshGroups() }
                        // Explicit images: a refused picture is said (desktop toast "Picture not used"); the group exists either way.
                        .onFailure { e -> errText(e).takeIf { it == Explicit.copy.identityRefusal }?.let { InAppBanner.show("explicit-picture", Explicit.copy.pictureNotUsedTitle, it, null) } } }
                    onDismiss(); onOpen(g)
                }
                .onFailure { error = it.message?.removePrefix("Failed: ")?.ifBlank { null } ?: "Failed to create group" }
            creating = false
        }
    }

    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(horizontal = 16.dp).padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("New group chat", Cl.Roles.modalTitle)
            ClText("Name it, add a photo, and pick who's in.", Cl.Roles.bodySm, ClTone.Secondary)
            GroupPhotoPicker(null, name.ifBlank { "Group" }, photo, onPicked = { photo = it }, onRemove = { photo = null }) {
                ClInput(name, {
                    name = it; error = null
                    egg = if (it.trim().equals("cuttlefish", ignoreCase = true)) "👁 the cuttlefish hears all." else null
                }, label = "Group name", placeholder = placeholder, note = egg, modifier = Modifier.weight(1f))
            }
            ClText("Members", Cl.Roles.fieldLabel, ClTone.Secondary)
            ClSearchField(search, { search = it }, "Search friends", clearable = true)
            // Owner 2026-11-20: picked friends stay listed (ticked) while the search narrows the rest.
            val shown = friends?.let { FriendPick.visible(it, search, picked, { p -> p.userId }, { p -> listOf(p.username, p.tag) }) }
            val matched = friends?.let { FriendPick.matchCount(it, search) { p -> listOf(p.username, p.tag) } } ?: 0
            when {
                friends == null && failed -> ClText("Couldn't load your friends", Cl.Roles.caption, ClTone.Careful)
                friends == null -> ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary)
                friends.isEmpty() -> ClText("No friends yet", Cl.Roles.caption, ClTone.Tertiary)
                matched == 0 && shown.isNullOrEmpty() -> ClText(FriendPick.noMatch(search), Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(vertical = 12.dp))
                else -> LazyColumn(Modifier.heightIn(max = 320.dp)) {
                    if (matched == 0) item(key = "no-match") { ClText(FriendPick.noMatch(search), Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp)) }
                    items(shown.orEmpty(), key = { it.userId }) { p ->
                        val on = p.userId in picked
                        val atCap = picked.size >= MAX_GROUP_PICKS
                        PickerRow(p, trailing = { ClCheckbox(on, { toggle -> if (!toggle || !atCap) picked = if (toggle) picked + p.userId else picked - p.userId }) }) {
                            if (on) picked = picked - p.userId else if (!atCap) picked = picked + p.userId
                        }
                    }
                }
            }
            val hint = when {
                picked.size >= MAX_GROUP_PICKS -> "Group limit reached (200 with you)"
                picked.isNotEmpty() -> "${picked.size} selected"
                else -> "Pick at least one friend"
            }
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClText(hint, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.weight(1f))
                ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !creating)
                ClButton("Create group", { create() }, size = ClButtonSize.Sm, loading = creating, enabled = !creating, modifier = Modifier.padding(start = 8.dp))
            }
        }
    }

    twoOf?.let { p ->
        val shownCount = remember { groupOfTwoShown++ }
        Dialog(onDismissRequest = { twoOf = null }) {
            val shape = RoundedCornerShape(Cl.Radii.xl.dp)
            Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClIcon(ClIcons.Chat, 18.dp, Cl.Colors.lume)
                    ClText(TWO_TITLES[shownCount % TWO_TITLES.size], Cl.Roles.modalTitle)
                }
                ClText(TWO_BODIES[shownCount % TWO_BODIES.size].replace("{name}", p.username), Cl.Roles.body, ClTone.Secondary)
                // Stacked, not side by side: in a phone-width dialog the two labels squeezed "Open DM with …" into a wrapped stub (CHAT-146).
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton("Open DM with ${p.username}", {
                        twoOf = null
                        scope.launch { runCatching { Core.engine.openDm(p.userId) }.onSuccess { onDismiss(); onOpen(it) }.onFailure { error = it.message?.removePrefix("Failed: ") } }
                    }, size = ClButtonSize.Sm, modifier = Modifier.fillMaxWidth())
                    ClButton("Make the group anyway", { groupOfTwoInsisted++; twoOf = null; create(skipTwo = true) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, modifier = Modifier.fillMaxWidth())
                }
            }
        }
    }
}

/** ACC-060 "Beacon": a group appeared that I did not just create = I was added to it (desktop `group:member_added`). */
internal object GroupJoinCue { @Volatile var mineAt = 0L }
