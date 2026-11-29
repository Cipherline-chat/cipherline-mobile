import SwiftUI

/// Desktop GroupSettingsModal (see Android GroupSettings.kt): rename with desktop's save hints,
/// Members with a count, "Add people" (friends not already in), and Leave Group.
struct GroupSettingsSheet: View {
    let conversation: ConversationFfi
    let onDismiss: () -> Void
    let onLeave: () -> Void
    @State private var title: String
    @State private var saving = false
    @State private var error: String?
    @State private var members: [MemberFfi]?
    @State private var membersFailed = false
    @State private var adding = false

    init(conversation: ConversationFfi, onDismiss: @escaping () -> Void, onLeave: @escaping () -> Void) {
        self.conversation = conversation; self.onDismiss = onDismiss; self.onLeave = onLeave
        _title = State(initialValue: conversation.title ?? "")
    }

    @State private var photo: Data?
    var body: some View {
        let trimmed = title.trimmingCharacters(in: .whitespaces)
        let dirty = trimmed != (conversation.title ?? "").trimmingCharacters(in: .whitespaces) || photo != nil
        let hint = saving ? "Saving…" : trimmed.isEmpty ? "Give the group a name to save" : dirty ? "Unsaved changes" : "Change the name or photo to save"
        VStack(alignment: .leading, spacing: 10) {
            ClText("Group settings", Cl.Roles.modalTitle)
            ClText("Rename the group, change its photo, and see who's in.", Cl.Roles.bodySm, tone: .secondary)
            GroupPhotoPicker(conversationId: conversation.id, title: conversation.title ?? "Group", pending: $photo,
                             trailing: AnyView(ClInput(text: $title, label: "Group name", placeholder: "Enter group name…").onChange(of: title) { _ in error = nil }))
            HStack {
                ClText("Members", Cl.Roles.fieldLabel, tone: .secondary)
                if let members { ClText("\(members.count)", Cl.Roles.monoSm, tone: .tertiary) }
                Spacer()
                ClButton("Add people", variant: .ghost, size: .sm, enabled: members != nil, icon: .addFriend) { adding = true }
            }
            if membersFailed {
                HStack(spacing: 4) {
                    ClText("Couldn't load members.", Cl.Roles.caption, tone: .tertiary)
                    ClButton("Try again", variant: .link, size: .sm) { load() }
                }
            } else if let members {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(members, id: \.userId) { m in ClTracked {
                            HStack(spacing: 10) {
                                ClAvatar(id: m.userId, name: m.username, size: 30)
                                ClText(m.username, Cl.Roles.rowTitle, lines: 1)
                            }
                            .padding(.vertical, 6)
                        }}
                    }
                }
                .frame(maxHeight: 260)
            } else {
                ClText("Loading members…", Cl.Roles.caption, tone: .tertiary)
            }
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            HStack {
                ClText(hint, Cl.Roles.caption, tone: dirty && !trimmed.isEmpty ? .warm : .tertiary)
                Spacer()
                ClButton("Cancel", variant: .ghost, size: .sm, action: onDismiss)
                ClButton("Save", size: .sm, enabled: dirty && !trimmed.isEmpty && !saving, loading: saving) {
                    Task {
                        saving = true
                        do {
                            if trimmed != (conversation.title ?? "").trimmingCharacters(in: .whitespaces) { try await Core.shared.engine.renameGroup(conversationId: conversation.id, title: trimmed) }
                            if let photo { _ = try await Core.shared.engine.setGroupImage(conversationId: conversation.id, bytes: photo); await Avatars.shared.refreshGroups() }
                            onDismiss()
                        }
                        catch { self.error = errorText(error) }
                        saving = false
                    }
                }
            }
            ClButton("Leave Group", variant: .ghost, size: .sm, icon: .signOut, action: onLeave)
            Spacer(minLength: 0)
        }
        .padding(16)
        .background(Cl.Colors.deep.ignoresSafeArea())
        .task { load() }
        .sheet(isPresented: $adding, onDismiss: load) { ClPopupHost {
            AddPeopleSheet(conversationId: conversation.id, inGroup: Set((members ?? []).map(\.userId))) { adding = false }
        } }
    }

    private func load() {
        Task {
            membersFailed = false
            do { members = try await Core.shared.engine.groupMembers(conversationId: conversation.id) } catch { membersFailed = true }
        }
    }
}

private struct AddPeopleSheet: View {
    let conversationId: String
    let inGroup: Set<String>
    let onDone: () -> Void
    @State private var picked: Set<String> = []
    @State private var busy = false
    @State private var error: String?
    // Owner 2026-11-20: "Adding users to a group needs a search to find people in your friends list" (desktop AddGroupMembersPicker:
    // "Search friends", `No friends match "…"`). Only friends who are not in the group are listed, exactly as before.
    @State private var search = ""

    var body: some View {
        let friends = (Core.shared.engine.friends()?.accepted ?? []).filter { !inGroup.contains($0.userId) }.sorted { $0.username.lowercased() < $1.username.lowercased() }
        let names: (PersonFfi) -> [String?] = { [$0.username, $0.tag] }
        let matched = FriendPick.matchCount(friends, query: search, names: names)
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                ClText("Add people", Cl.Roles.modalTitle)
                Spacer()
                if !picked.isEmpty { ClText("\(picked.count) selected", Cl.Roles.caption, tone: .accent) }
            }
            if friends.isEmpty { ClText("All your friends are already in this group", Cl.Roles.body, tone: .secondary) }
            else { ClSearchField(text: $search, placeholder: "Search friends", clearable: true) }
            if !friends.isEmpty && matched == 0 { ClText(FriendPick.noMatch(search), Cl.Roles.caption, tone: .tertiary).padding(.vertical, 4) }
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(FriendPick.visible(friends, query: search, keep: picked, id: { $0.userId }, names: names), id: \.userId) { p in ClTracked {
                        HStack(spacing: 10) {
                            ClAvatar(id: p.userId, name: p.username, size: 32)
                            ClText(p.username, Cl.Roles.rowTitle, lines: 1).frame(maxWidth: .infinity, alignment: .leading)
                            ClCheckbox(checked: Binding(get: { picked.contains(p.userId) }, set: { on in if on { picked.insert(p.userId) } else { picked.remove(p.userId) } }))
                        }
                        .padding(.vertical, 6)
                        .frame(minHeight: 48)
                        .contentShape(Rectangle())
                        // UT-N: the whole row toggles, not only the box.
                        .onTapGesture { if picked.contains(p.userId) { picked.remove(p.userId) } else { picked.insert(p.userId) } }
                    }}
                }
            }
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            HStack {
                Spacer()
                ClButton("Cancel", variant: .ghost, size: .sm, action: onDone)
                ClButton("Add", size: .sm, enabled: !picked.isEmpty && !busy, loading: busy) {
                    Task {
                        busy = true
                        for id in picked { do { try await Core.shared.engine.addGroupMember(conversationId: conversationId, userId: id) } catch { self.error = errorText(error) } }
                        busy = false
                        if error == nil { onDone() }
                    }
                }
            }
        }
        .padding(16)
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}

/// Desktop CloseChatDialog: "Leave group?" (requires the history tick) / "Close chat?".
struct CloseChatSheet: View {
    let conversation: ConversationFfi
    let onDismiss: () -> Void
    let onDone: () -> Void
    @State private var checked = false
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        let group = conversation.kind == "group"
        let name = conversationTitle(conversation)
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                ClIconView(icon: group ? .signOut : .hide, size: 18, color: Cl.Colors.flash)
                ClText(group ? "Leave group?" : "Close chat?", Cl.Roles.modalTitle)
            }
            ClText(group ? "Leaving \(name) will permanently delete your local chat history. You won't be able to rejoin unless added again."
                         : "Close your chat with \(name)? It stays hidden until a new message is exchanged.", Cl.Roles.body, tone: .secondary)
            ClCheckbox(checked: $checked, label: group ? "I understand my chat history will be deleted" : "Also delete all local chat history forever")
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            if group && !checked { ClText("Tick the box to continue", Cl.Roles.caption, tone: .tertiary) }
            HStack(spacing: 10) {
                ClButton("Cancel", variant: .ghost, action: onDismiss)
                ClButton(group ? "Leave group" : checked ? "Delete & close" : "Close chat", variant: group || checked ? .danger : .primary,
                         enabled: !(group && !checked) && !busy, loading: busy) {
                    Task {
                        busy = true
                        do {
                            if group { try await Core.shared.engine.leaveGroup(conversationId: conversation.id) }
                            else { Core.shared.engine.closeChat(conversationId: conversation.id, deleteHistory: checked) }
                            onDone()
                        } catch { self.error = errorText(error) }
                        busy = false
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .padding(20)
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}
