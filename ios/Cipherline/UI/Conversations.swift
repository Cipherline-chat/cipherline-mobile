import SwiftUI

func conversationTitle(_ c: ConversationFfi) -> String {
    c.title ?? (c.displayName.isEmpty ? nil : c.displayName) ?? c.otherUserId.flatMap { Core.shared.engine.userName(userId: $0) } ?? (c.kind == "group" ? "Group" : "Direct message")
}

extension PersonFfi: Identifiable { public var id: String { userId } }

/// Desktop AddToGroupModal as a sheet: pick one of your group chats to add the person to.
struct AddToGroupSheet: View {
    let userId: String
    let name: String
    let onDismiss: () -> Void
    @State private var groups: [ConversationFfi]?
    @State private var busy: String?
    @State private var message: String?
    @State private var added = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ClText("Add \(name) to a group chat", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.horizontal, 8).padding(.top, 16)
            if let message { ClText(message, Cl.Roles.bodySm, tone: added ? .ok : .careful).padding(.horizontal, 8) }
            if let g = groups {
                if g.isEmpty {
                    ClEmptyState(title: "No group chats", body_: "Create a group from Messages, then add people to it.") { EmptyView() }
                } else {
                    ScrollView {
                        ForEach(g, id: \.id) { c in
                            Button {
                                busy = c.id; message = nil
                                Task {
                                    do { try await Core.shared.engine.addGroupMember(conversationId: c.id, userId: userId); added = true; message = "\(name) was added to \(conversationTitle(c))" }
                                    catch { message = "Couldn’t add \(name)" }
                                    busy = nil
                                    if added { try? await Task.sleep(nanoseconds: 1_200_000_000); onDismiss() }
                                }
                            } label: {
                                HStack(spacing: 12) {
                                    ClAvatar(id: c.id, name: conversationTitle(c), size: 36)
                                    ClText(conversationTitle(c), Cl.Roles.actionItem, lines: 1).frame(maxWidth: .infinity, alignment: .leading)
                                    if busy == c.id { ClText("Adding…", Cl.Roles.caption, tone: .tertiary) }
                                }
                                .padding(.horizontal, 8).frame(minHeight: 56).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain).disabled(busy != nil || added)
                        }
                    }
                }
            } else { ClText("Loading…", Cl.Roles.caption, tone: .tertiary).padding(8) }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 8)
        .background(Cl.Colors.deep.ignoresSafeArea())
        .task { groups = Core.shared.engine.conversations().filter { $0.kind == "group" } }
    }
}
