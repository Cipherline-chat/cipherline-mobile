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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClCheckbox
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.launch
import uniffi.cl_ffi.ConversationFfi
import uniffi.cl_ffi.MemberFfi

/**
 * Desktop GroupSettingsModal: "Rename the group, change its photo, and see who's in." — the
 * name with Save (hints: "Change the name or photo to save" / "Unsaved changes" / "Give the
 * group a name to save"), Members with a count and "Add people" (friends not already in).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun GroupSettingsSheet(conversation: ConversationFfi, onDismiss: () -> Unit, onLeave: () -> Unit) {
    val scope = rememberCoroutineScope()
    val original = conversation.title ?: ""
    var title by remember { mutableStateOf(original) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var members by remember { mutableStateOf<List<MemberFfi>?>(null) }
    var membersFailed by remember { mutableStateOf(false) }
    var adding by remember { mutableStateOf(false) }
    var photo by remember { mutableStateOf<ByteArray?>(null) }
    fun load() {
        scope.launch {
            membersFailed = false
            runCatching { Core.engine.groupMembers(conversation.id) }.onSuccess { members = it }.onFailure { membersFailed = true }
        }
    }
    LaunchedEffect(Unit) { load() }
    val trimmed = title.trim()
    val dirty = trimmed != original.trim() || photo != null
    val hint = when {
        saving -> "Saving…"
        trimmed.isEmpty() -> "Give the group a name to save"
        dirty -> "Unsaved changes"
        else -> "Change the name or photo to save"
    }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(horizontal = 16.dp).padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Group settings", Cl.Roles.modalTitle)
            ClText("Rename the group, change its photo, and see who's in.", Cl.Roles.bodySm, ClTone.Secondary)
            GroupPhotoPicker(conversation.id, conversation.title ?: "Group", photo, onPicked = { photo = it; error = null }) {
                ClInput(title, { title = it; error = null }, label = "Group name", placeholder = "Enter group name…", modifier = Modifier.weight(1f))
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClText("Members", Cl.Roles.fieldLabel, ClTone.Secondary)
                members?.let { ClText("  ${it.size}", Cl.Roles.monoSm, ClTone.Tertiary) }
                Box(Modifier.weight(1f))
                ClButton("Add people", { adding = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.AddFriend, enabled = members != null)
            }
            when {
                membersFailed -> Row(verticalAlignment = Alignment.CenterVertically) {
                    ClText("Couldn't load members. ", Cl.Roles.caption, ClTone.Tertiary)
                    ClButton("Try again", ::load, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
                }
                members == null -> ClText("Loading members…", Cl.Roles.caption, ClTone.Tertiary)
                else -> LazyColumn(Modifier.heightIn(max = 260.dp)) {
                    items(members!!, key = { it.userId }) { m ->
                        Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            ClAvatar(m.userId, m.username, 30.dp)
                            ClText(m.username, Cl.Roles.rowTitle, maxLines = 1)
                        }
                    }
                }
            }
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClText(hint, Cl.Roles.caption, if (dirty && trimmed.isNotEmpty()) ClTone.Warm else ClTone.Tertiary, modifier = Modifier.weight(1f))
                ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                ClButton("Save", {
                    scope.launch {
                        saving = true
                        runCatching {
                            if (trimmed != original.trim()) Core.engine.renameGroup(conversation.id, trimmed)
                            photo?.let { Core.engine.setGroupImage(conversation.id, it) }
                        }.onSuccess { if (photo != null) chat.cipherline.nativeapp.core.Avatars.refreshGroups(); onDismiss() }
                            .onFailure { error = it.message?.removePrefix("Failed: ") ?: "Failed to save" }
                        saving = false
                    }
                }, size = ClButtonSize.Sm, loading = saving, enabled = dirty && trimmed.isNotEmpty() && !saving, modifier = Modifier.padding(start = 8.dp))
            }
            ClButton("Leave Group", onLeave, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.SignOut)
        }
    }
    if (adding) AddPeopleSheet(conversation.id, members.orEmpty().map { it.userId }.toSet(), onDismiss = { adding = false; load() })
}

/** Friends not already in the group; each pick is `POST /conversations/:id/invite`. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AddPeopleSheet(conversationId: String, inGroup: Set<String>, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    val friends = remember { Core.engine.friends()?.accepted.orEmpty().filter { it.userId !in inGroup }.sortedBy { it.username.lowercase() } }
    var picked by remember { mutableStateOf(setOf<String>()) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // Owner 2026-11-20: "Adding users to a group needs a search to find people in your friends list" (desktop AddGroupMembersPicker:
    // ClSearch "Search friends", `No friends match "…"`). Only friends who are not in the group are listed, exactly as before.
    var search by remember { mutableStateOf("") }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(horizontal = 16.dp).padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClText("Add people", Cl.Roles.modalTitle, modifier = Modifier.weight(1f))
                if (picked.isNotEmpty()) ClText("${picked.size} selected", Cl.Roles.caption, ClTone.Accent)
            }
            if (friends.isEmpty()) ClText("All your friends are already in this group", Cl.Roles.body, ClTone.Secondary)
            else chat.cipherline.nativeapp.design.ClSearchField(search, { search = it }, "Search friends", clearable = true)
            val shown = FriendPick.visible(friends, search, picked, { it.userId }, { listOf(it.username, it.tag) })
            val matched = FriendPick.matchCount(friends, search) { listOf(it.username, it.tag) }
            if (friends.isNotEmpty() && matched == 0) ClText(FriendPick.noMatch(search), Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(vertical = 4.dp))
            LazyColumn(Modifier.heightIn(max = 360.dp)) {
                items(shown, key = { it.userId }) { p ->
                    // UT-N: the whole row toggles (tapping the name did nothing; only the box worked).
                    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable { picked = if (p.userId in picked) picked - p.userId else picked + p.userId }.padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        ClAvatar(p.userId, p.username, 32.dp)
                        ClText(p.username, Cl.Roles.rowTitle, maxLines = 1, modifier = Modifier.weight(1f))
                        ClCheckbox(p.userId in picked, { on -> picked = if (on) picked + p.userId else picked - p.userId })
                    }
                }
            }
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.weight(1f))
                ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                ClButton("Add", {
                    scope.launch {
                        busy = true
                        for (id in picked) runCatching { Core.engine.addGroupMember(conversationId, id) }.onFailure { error = it.message?.removePrefix("Failed: ") }
                        busy = false
                        if (error == null) onDismiss()
                    }
                }, size = ClButtonSize.Sm, enabled = picked.isNotEmpty() && !busy, loading = busy)
            }
        }
    }
}

/**
 * Desktop CloseChatDialog. Group: "Leave group?" — requires ticking "I understand my chat
 * history will be deleted". DM: "Close chat?" — hidden until a new message; optionally delete.
 */
@Composable
fun CloseChatDialog(conversation: ConversationFfi, onDismiss: () -> Unit, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    val group = conversation.kind == "group"
    val name = conversationTitle(conversation)
    var checked by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    Dialog(onDismissRequest = onDismiss) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClIcon(if (group) ClIcons.SignOut else ClIcons.Hide, 18.dp, Cl.Colors.flash)
                ClText(if (group) "Leave group?" else "Close chat?", Cl.Roles.modalTitle)
            }
            ClText(
                if (group) "Leaving $name will permanently delete your local chat history. You won't be able to rejoin unless added again."
                else "Close your chat with $name? It stays hidden until a new message is exchanged.",
                Cl.Roles.body, ClTone.Secondary,
            )
            ClCheckbox(checked, { checked = it }, label = if (group) "I understand my chat history will be deleted" else "Also delete all local chat history forever")
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            if (group && !checked) ClText("Tick the box to continue", Cl.Roles.caption, ClTone.Tertiary)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost)
                ClButton(
                    if (group) "Leave group" else if (checked) "Delete & close" else "Close chat",
                    {
                        scope.launch {
                            busy = true
                            runCatching { if (group) Core.engine.leaveGroup(conversation.id) else Core.engine.closeChat(conversation.id, checked) }
                                .onSuccess { onDone() }.onFailure { error = it.message?.removePrefix("Failed: ") ?: "Failed" }
                            busy = false
                        }
                    },
                    variant = if (group || checked) ClButtonVariant.Danger else ClButtonVariant.Primary,
                    enabled = !(group && !checked) && !busy, loading = busy,
                )
            }
        }
    }
}
