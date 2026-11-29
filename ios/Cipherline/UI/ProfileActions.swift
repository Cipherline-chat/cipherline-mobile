import SwiftUI

/// Desktop "Invite to Server" submenu (`Dashboard.tsx buildInviteToServerItems`) as a sheet — the twin of Android
/// `ui/ProfileActions.kt`: pick one of your servers and the friend is DMed an invite to it (end-to-end encrypted, the same
/// `server_invite` message the member list sends). Only servers you may invite people to are listed.
/// iOS: written blind — it has not been built or run.
struct InviteToServerSheet: View {
    let userId: String
    let name: String
    let onDismiss: () -> Void
    @State private var servers: [ServerFfi]?
    @State private var busy: String?
    @State private var message: String?
    @State private var sent = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ClText("Invite \(name) to a server", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.horizontal, 8).padding(.top, 16)
            if let message { ClText(message, Cl.Roles.bodySm, tone: sent ? .ok : .careful).padding(.horizontal, 8) }
            if let list = servers {
                if list.isEmpty {
                    ClEmptyState(title: "No servers to invite to", body_: "You can’t invite people to any of your servers.") { EmptyView() }
                } else {
                    ScrollView {
                        ForEach(list, id: \.serverId) { sv in
                            Button {
                                busy = sv.serverId; message = nil
                                Task {
                                    do {
                                        let inv: InviteLinkFfi
                                        if let r = try await Core.shared.engine.reusableInvite(serverId: sv.serverId) { inv = r } else { inv = try await Core.shared.engine.createInviteWith(serverId: sv.serverId, expiresInSeconds: 604800, maxUses: nil) }
                                        _ = try await Core.shared.engine.sendInviteToFriend(friendUserId: userId, url: inv.url)
                                        sent = true; message = "Invite to \(sv.name) sent to \(name)."
                                    } catch { message = errorText(error) }
                                    busy = nil
                                    if sent { try? await Task.sleep(nanoseconds: 1_200_000_000); onDismiss() }
                                }
                            } label: {
                                HStack(spacing: 12) {
                                    ServerIconView(serverId: sv.serverId, name: sv.name, attachment: sv.iconAttachment, size: 36, radius: 10)
                                    ClText(sv.name, Cl.Roles.actionItem, lines: 1).frame(maxWidth: .infinity, alignment: .leading)
                                    if busy == sv.serverId { ClText("Sending…", Cl.Roles.caption, tone: .tertiary) }
                                }
                                .padding(.horizontal, 8).frame(minHeight: 56).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain).disabled(busy != nil || sent)
                        }
                    }
                }
            } else { ClText("Loading…", Cl.Roles.caption, tone: .tertiary).padding(8) }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 8)
        .background(Cl.Colors.deep.ignoresSafeArea())
        .task { servers = (Core.shared.engine.servers() ?? []).filter { Core.shared.engine.srvAccess(serverId: $0.serverId).canCreateInvite } }
    }
}

/// Desktop `highFiveAgainLabel` (utils/profileExtras.ts): when the 24 h window reopens.
func highFiveAgainLabel(_ againAt: Date?, now: Date = Date()) -> String {
    let base = "You high-fived them today"
    guard let a = againAt, a > now else { return "\(base) - try again tomorrow" }
    let mins = Int((a.timeIntervalSince(now) / 60).rounded(.up))
    if mins < 60 { return "\(base) - try again in \(mins) minute\(mins == 1 ? "" : "s")" }
    let hours = Int((Double(mins) / 60).rounded(.up))
    return "\(base) - try again in about \(hours) hour\(hours == 1 ? "" : "s")"
}
