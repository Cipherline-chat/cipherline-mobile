import SwiftUI

// Desktop StartDMModal ("New message — Pick a friend to message.") and CreateGroupModal ("New
// group chat", 199-pick cap, the group-of-two prompt) — same rules as Android's NewChat.kt.
// The group photo comes with the avatar work (encrypted, key broadcast to members).

private let maxGroupPicks = 200 - 1
private let groupPlaceholders = ["e.g. The Cipherline Squad", "e.g. Secret Cuttlefish Society", "e.g. Operation Deep Blue", "e.g. The Encrypted Ones", "e.g. Just Between Us"]
private let twoTitles = ["That’s… a DM with extra steps.", "A group of two. Bold.", "Two people. In a group. Hm."]
private let twoBodies = [
    "A group of two is a DM in a trench coat. You and {name} already have a perfectly good one.",
    "Just you and {name}. A DM does that without anyone having to come up with a group name.",
    "Same two people, same encryption, one extra name to invent. Your call, though.",
]
/// Desktop shows the prompt until the user has insisted twice (GROUP_OF_TWO_INSIST_LIMIT).
private var groupOfTwoShown = 0
private var groupOfTwoInsisted = 0

private struct PickerRow<Trailing: View>: View {
    let p: PersonFfi
    /// Desktop StartDMModal's PeopleListbox shows presence; the group pickers (MemberPicker `plain`) do not.
    var presence = false
    let onTap: () -> Void
    @ViewBuilder var trailing: () -> Trailing
    var body: some View {
        Button(action: onTap) {
            HStack(spacing: 12) {
                // Owner 2026-11-23: no rings in the DM picker (ClPresenceStyle.noRings, the default for every list).
                ClAvatar(id: p.userId, name: p.username, size: 36, status: presence ? clPresenceOf(p.status) : nil,
                         onMobile: presence && p.onMobile, playing: presence && p.game != nil && p.status != "offline")
                VStack(alignment: .leading, spacing: 0) {
                    ClText(p.username, Cl.Roles.rowTitle, lines: 1)
                    ClText(p.tag, Cl.Roles.rowMeta, tone: .tertiary, lines: 1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                trailing()
            }
            .padding(.horizontal, 10).padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

/// Friends for the pickers: the cache at once, then a refresh.
private final class FriendPicker: ObservableObject {
    @Published var list: [PersonFfi]? = Core.shared.engine.friends()?.accepted.sorted { $0.username.lowercased() < $1.username.lowercased() }
    @Published var failed = false
    func load() {
        Task { @MainActor in
            do { list = try await Core.shared.engine.refreshFriends().accepted.sorted { $0.username.lowercased() < $1.username.lowercased() }; failed = false }
            catch { failed = list == nil }
        }
    }
}

struct NewMessageSheet: View {
    let onDismiss: () -> Void
    let onOpen: (ConversationFfi) -> Void
    let onNewGroup: () -> Void
    let onAddFriend: () -> Void
    @StateObject private var friends = FriendPicker()
    @State private var search = ""
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClText("New message", Cl.Roles.modalTitle)
            ClText("Pick a friend to message.", Cl.Roles.bodySm, tone: .secondary)
            ClSearchField(text: $search, placeholder: "Search friends", clearable: true)
                // Easter eggs (desktop StartDMModal): searching for the cuttlefish, or for yourself.
                .onChange(of: search) { v in
                    let t = v.trimmingCharacters(in: .whitespaces).lowercased()
                    if t == "cuttlefish" { Eggs.found("cuttlefish") } else if t == "me" || t == "myself" { Eggs.found("self-search") }
                }
            let q = search.trimmingCharacters(in: .whitespaces)
            let shown = friends.list.map { FriendPick.visible($0, query: q, keep: [], id: { $0.userId }, names: { [$0.username, $0.tag] }) }
            if friends.list == nil && friends.failed {
                ClEmptyState(title: "Couldn't load your friends") { ClButton("Try again", variant: .ghost, size: .sm) { friends.load() } }
            } else if friends.list == nil {
                ClText("Loading…", Cl.Roles.caption, tone: .tertiary)
            } else if friends.list!.isEmpty {
                ClEmptyState(title: "No friends yet") { ClButton("Add a friend", size: .sm, icon: .addFriend, action: onAddFriend) }
            } else if shown!.isEmpty {
                ClEmptyState(title: FriendPick.noMatch(q)) { ClButton("Add a friend", variant: .ghost, size: .sm, icon: .addFriend, action: onAddFriend) }
            } else {
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(shown!, id: \.userId) { p in ClTracked {
                            PickerRow(p: p, presence: true, onTap: {
                                Task {
                                    do { let c = try await Core.shared.engine.openDm(userId: p.userId); onDismiss(); onOpen(c) }
                                    catch { self.error = errorText(error) }
                                }
                            }) { EmptyView() }
                        }}
                    }
                }
            }
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            HStack {
                ClButton("New group chat", variant: .link, size: .sm, icon: .group, action: onNewGroup)
                Spacer()
                ClButton("Cancel", variant: .ghost, size: .sm, action: onDismiss)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Cl.Colors.deep.ignoresSafeArea())
        .onAppear { friends.load() }
    }
}

struct CreateGroupSheet: View {
    let onDismiss: () -> Void
    let onOpen: (ConversationFfi) -> Void
    @StateObject private var friends = FriendPicker()
    @State private var placeholder = groupPlaceholders.randomElement()!
    @State private var name = ""
    @State private var picked: Set<String> = []
    @State private var search = ""
    @State private var error: String?
    @State private var creating = false
    @State private var photo: Data?
    @State private var twoOf: PersonFfi?
    @State private var twoShown = 0

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClText("New group chat", Cl.Roles.modalTitle)
            ClText("Name it, add a photo, and pick who's in.", Cl.Roles.bodySm, tone: .secondary)
            GroupPhotoPicker(conversationId: nil, title: name.isEmpty ? "Group" : name, pending: $photo, onRemove: { photo = nil },
                             trailing: AnyView(ClInput(text: $name, label: "Group name", placeholder: placeholder,
                                                       note: name.trimmingCharacters(in: .whitespaces).lowercased() == "cuttlefish" ? "👁 the cuttlefish hears all." : nil)
                                .onChange(of: name) { _ in error = nil }))
            ClText("Members", Cl.Roles.fieldLabel, tone: .secondary)
            ClSearchField(text: $search, placeholder: "Search friends", clearable: true)
            let q = search.trimmingCharacters(in: .whitespaces)
            if let list = friends.list {
                // Owner 2026-11-20: picked friends stay listed (ticked) while the search narrows the rest.
                let names: (PersonFfi) -> [String?] = { [$0.username, $0.tag] }
                let matched = FriendPick.matchCount(list, query: q, names: names)
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        if list.isEmpty { ClText("No friends yet", Cl.Roles.caption, tone: .tertiary) }
                        else if matched == 0 { ClText(FriendPick.noMatch(q), Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 10).padding(.vertical, 8) }
                        ForEach(FriendPick.visible(list, query: q, keep: picked, id: { $0.userId }, names: names), id: \.userId) { p in ClTracked {
                            let on = picked.contains(p.userId)
                            PickerRow(p: p, onTap: { toggle(p.userId) }) {
                                ClCheckbox(checked: Binding(get: { on }, set: { _ in toggle(p.userId) }))
                            }
                        }}
                    }
                }
                .frame(maxHeight: 320)
            } else {
                ClText(friends.failed ? "Couldn't load your friends" : "Loading…", Cl.Roles.caption, tone: friends.failed ? .careful : .tertiary)
            }
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            // The actions sit at the bottom of the sheet, thumb-reachable (they floated mid-sheet with a short friends list).
            Spacer(minLength: 0)
            HStack {
                ClText(picked.count >= maxGroupPicks ? "Group limit reached (200 with you)" : picked.isEmpty ? "Pick at least one friend" : "\(picked.count) selected", Cl.Roles.caption, tone: .tertiary)
                Spacer()
                ClButton("Cancel", variant: .ghost, size: .sm, enabled: !creating, action: onDismiss)
                ClButton("Create group", size: .sm, enabled: !creating, loading: creating) { create() }
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Cl.Colors.deep.ignoresSafeArea())
        .onAppear { friends.load() }
        .alert(twoTitles[twoShown % twoTitles.count], isPresented: Binding(get: { twoOf != nil }, set: { if !$0 { twoOf = nil } }), presenting: twoOf) { p in
            Button("Make the group anyway") { groupOfTwoInsisted += 1; twoOf = nil; create(skipTwo: true) }
            Button("Open DM with \(p.username)") {
                twoOf = nil
                Task { do { let c = try await Core.shared.engine.openDm(userId: p.userId); onDismiss(); onOpen(c) } catch { self.error = errorText(error) } }
            }
        } message: { p in
            Text(twoBodies[twoShown % twoBodies.count].replacingOccurrences(of: "{name}", with: p.username))
        }
    }

    private func toggle(_ id: String) {
        if picked.contains(id) { picked.remove(id) } else if picked.count < maxGroupPicks { picked.insert(id) }
    }

    private func create(skipTwo: Bool = false) {
        if name.trimmingCharacters(in: .whitespaces).isEmpty { error = "Group name is required"; return }
        if picked.isEmpty { error = "Select at least one friend"; return }
        if !skipTwo && picked.count == 1 && groupOfTwoInsisted < 2, let p = friends.list?.first(where: { $0.userId == picked.first }) {
            twoShown = groupOfTwoShown; groupOfTwoShown += 1
            Eggs.found("group-of-two")
            twoOf = p
            return
        }
        Task {
            creating = true; error = nil
            do {
                SoundCounts.mineAt = Date(); let c = try await Core.shared.engine.createGroup(title: name.trimmingCharacters(in: .whitespaces), userIds: Array(picked))
                // The group exists now: attach the photo. A failed photo never undoes the group (settable later).
                if let photo {
                    do { _ = try await Core.shared.engine.setGroupImage(conversationId: c.id, bytes: photo); await Avatars.shared.refreshGroups() }
                    // Explicit images: a refused picture is said (desktop toast "Picture not used"); the group exists either way.
                    catch { let t = errorText(error); if t == ExplicitStore.shared.copy.identityRefusal { InAppBanner.shared.show(key: "explicit-picture", title: ExplicitStore.shared.copy.pictureNotUsedTitle, body: t, openId: nil) } }
                }
                onDismiss(); onOpen(c)
            }
            catch { self.error = errorText(error) }
            creating = false
        }
    }
}
