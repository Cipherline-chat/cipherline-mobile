import SwiftUI

// Desktop `StorageSettings` sections D (Conversation storage) and E (Orphaned chats) with
// `PurgeControls`. Twin of android ui/StoragePane.kt — LOCAL ONLY: other devices and the people
// you talked to keep their copies. (notif-settings lane — written without a Mac, not built.)

private struct PendingClear: Identifiable {
    let id = UUID()
    let title: String
    let count: UInt32
    let windowLabel: String
    var warning: String? = nil
    let commit: () -> Void
}

struct ConversationStorageCards: View {
    @State private var version = 0
    @State private var overview: StorageOverviewFfi?
    @State private var used: Int64?
    @State private var showAll = false
    @State private var menuFor: ConvStorageFfi?
    @State private var pending: PendingClear?
    @State private var cleared: String?
    @State private var channelServer: [String: ServerFfi] = [:]   // SRV-071 (blind): channel id -> its server

    private func bytes(_ n: UInt64) -> String { ByteCountFormatter.string(fromByteCount: Int64(n), countStyle: .file) }

    var body: some View {
        let rows = (overview?.rows ?? []).filter { !$0.orphaned }
        let orphans = (overview?.rows ?? []).filter { $0.orphaned }
        let shown = showAll ? rows : Array(rows.prefix(10))
        let biggest = max(rows.map(\.bytes).max() ?? 1, 1)
        SdCard(title: "Space used on this device") {
            SdRow(title: "Everything", icon: .storage, first: true) {
                ClText(used.map { ByteCountFormatter.string(fromByteCount: $0, countStyle: .file) } ?? "…", Cl.Roles.monoStrong, tone: .accent)
            }
            // usertest3 (Android usability2 twin): the totals drop under the label instead of crushing it.
            AdaptiveTrailing(stackGap: 2) {
                ClText("Conversation storage", Cl.Roles.bodyStrong)
                ClText(overview.map { "\(bytes($0.totalBytes)) · \($0.totalMessages) msgs" } ?? "", Cl.Roles.caption, tone: .tertiary)
            }.padding(.top, 14)
            if overview == nil {
                ClText("Counting…", Cl.Roles.caption, tone: .tertiary).padding(.vertical, 14)
            } else if overview!.rows.isEmpty {
                ClText("No messages stored locally yet.", Cl.Roles.caption, tone: .tertiary).padding(.vertical, 14)
            } else {
                // SRV-071 (blind): per-server totals, each clearable whole.
                let perServer = Dictionary(grouping: rows.filter { $0.kind == "channel" && channelServer[$0.id] != nil }, by: { channelServer[$0.id]!.serverId })
                if !perServer.isEmpty {
                    ClSectionLabel(text: "Servers", padded: false).padding(.top, 12)
                    VStack(spacing: 12) {
                        ForEach(perServer.keys.sorted(), id: \.self) { sid in
                            let rs = perServer[sid]!, name = channelServer[rs[0].id]!.name
                            let tb = rs.reduce(Int64(0)) { $0 + Int64($1.bytes) }, tm = rs.reduce(0) { $0 + Int($1.messages) }
                            AdaptiveTrailing(gap: 8, stackGap: 6) {
                                VStack(alignment: .leading, spacing: 2) {
                                    ClText(name, Cl.Roles.bodyStrong).lineLimit(1)
                                    ClText("\(bytes(UInt64(tb))) · \(tm) msgs · \(rs.count) channel\(rs.count == 1 ? "" : "s")", Cl.Roles.caption, tone: .tertiary)
                                }
                                // conv-state: per-server "Purge older than…" (this device only; pinned/saved kept) — blind.
                                ClButton("Purge…", variant: .ghost, size: .sm) {
                                    let n = Core.shared.engine.serverPurgePreview(serverId: sid, olderThanMs: 0)
                                    pending = PendingClear(title: name, count: n, windowLabel: "Everything", warning: "This cannot be undone. It clears every channel of this server on this device only: other members and your other devices keep their copies. Pinned and saved messages are kept, and purged messages are not downloaded again.") {
                                        let removed = Core.shared.engine.serverPurge(serverId: sid, olderThanMs: 0)
                                        cleared = removed > 0 ? "Removed \(removed) messages from this device." : "Nothing was removed."; version += 1
                                    }
                                }
                            }
                        }
                    }
                    ClSectionLabel(text: "Chats", padded: false).padding(.top, 14)
                }
                VStack(spacing: 12) {
                    ForEach(shown, id: \.id) { r in
                        VStack(alignment: .leading, spacing: 4) {
                            AdaptiveTrailing(gap: 8, stackGap: 6) {
                                VStack(alignment: .leading, spacing: 2) {
                                    HStack(spacing: 6) { ClText(r.title, Cl.Roles.bodyStrong).lineLimit(1); SdChip(text: r.kind == "group" ? "Group" : r.kind == "channel" ? (channelServer[r.id]?.name ?? "Left server") : "DM", tone: .dim) }
                                    ClText("\(bytes(r.bytes)) · \(r.messages) msgs\(r.attachments > 0 ? " · \(r.attachments) attachments" : "")", Cl.Roles.caption, tone: .tertiary)
                                }
                                ClButton("Purge…", variant: .ghost, size: .sm) { menuFor = r }
                            }
                            GeometryReader { g in
                                ZStack(alignment: .leading) {
                                    Capsule().fill(Cl.Colors.border)
                                    Capsule().fill(Cl.Colors.lume).frame(width: g.size.width * CGFloat(max(0.02, Double(r.bytes) / Double(biggest))))
                                }
                            }.frame(height: 4)
                        }
                    }
                }.padding(.top, 10)
                if rows.count > 10 { ClButton(showAll ? "Show fewer" : "Show all \(rows.count) chats", variant: .ghost, size: .sm) { showAll.toggle() }.padding(.top, 10) }
            }
            if let c = cleared { ClText(c, Cl.Roles.caption, tone: .accent).padding(.top, 10) }
            ClButton("Purge all local messages", variant: .danger, enabled: (overview?.totalMessages ?? 0) > 0) {
                pending = PendingClear(title: "every conversation", count: overview?.totalMessages ?? 0, windowLabel: "Everything") {
                    let n = Core.shared.engine.clearAllLocalHistory(); cleared = "Purged \(n) messages from this device."; version += 1
                }
            }.padding(.top, 14)
        }
        if !orphans.isEmpty {
            SdCard(title: "Orphaned chats") {
                ForEach(Array(orphans.enumerated()), id: \.element.id) { i, r in
                    SdRow(title: "Unknown chat", value: "\(bytes(r.bytes)) · \(r.messages) messages", icon: .archive, first: i == 0) {
                        ClButton("Delete History", variant: .danger, size: .sm) {
                            pending = PendingClear(title: "this orphaned chat", count: r.messages, windowLabel: "Everything") {
                                _ = Core.shared.engine.clearHistoryOlderThan(conversationId: r.id, olderThanMs: 0); version += 1
                            }
                        }
                    }
                }
            }
        }
        Color.clear.frame(height: 0)
            .task(id: version) {
                var map: [String: ServerFfi] = [:]
                for sv in Core.shared.engine.servers() ?? [] { for c in Core.shared.engine.serverLayout(serverId: sv.serverId)?.channels ?? [] { map[c.channelId] = sv } }
                channelServer = map
                overview = Core.shared.engine.conversationStorage()
                used = await Task.detached { dirSize(URL(fileURLWithPath: NSHomeDirectory())) }.value
            }
            .confirmationDialog(menuFor.map { "Purge older than… · \($0.title)" } ?? "", isPresented: Binding(get: { menuFor != nil }, set: { if !$0 { menuFor = nil } }), titleVisibility: .visible) {
                if let r = menuFor {
                    ForEach(purgeWindows(), id: \.olderThanMs) { w in
                        let n = Core.shared.engine.purgePreview(conversationId: r.id, olderThanMs: w.olderThanMs)
                        if n > 0 {
                            Button("\(w.olderThanMs == 0 ? w.label : "Older than \(w.label)") (\(n))", role: .destructive) {
                                pending = PendingClear(title: r.title, count: n, windowLabel: w.label) {
                                    let removed = Core.shared.engine.clearHistoryOlderThan(conversationId: r.id, olderThanMs: w.olderThanMs)
                                    cleared = "Purged \(removed) messages from \(r.title)."; version += 1
                                }
                            }
                        }
                    }
                }
            }
            .alert(pending.map { $0.count == 0 ? "Nothing to purge" : "Purge messages" } ?? "", isPresented: Binding(get: { pending != nil }, set: { if !$0 { pending = nil } })) {
                Button("Cancel", role: .cancel) { pending = nil }
                Button("Delete \(pending?.count ?? 0)", role: .destructive) { pending?.commit(); pending = nil }
            } message: {
                if let p = pending {
                    Text("This will permanently delete \(p.count) \(p.count == 1 ? "message" : "messages")\(p.windowLabel == "Everything" ? "" : " older than \(p.windowLabel)") from \(p.title) on this device. \(p.warning ?? "This cannot be undone. Other devices and recipients keep their copies.")")
                }
            }
    }
}
