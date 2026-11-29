import SwiftUI

/// Server Settings → Storage (desktop ServerStoragePanel + ServerStorageGracePanel; see Android
/// ServerStorage.kt). Core: `cl-sync/src/server_storage.rs`. The API enforces every limit.
struct ServerStorageTab: View {
    let server: ServerFfi
    let onOpenEmojis: () -> Void
    @ObservedObject private var core = Core.shared
    @State private var detail: StorageDetailFfi?
    @State private var error: String?
    @State private var tick = 0
    @State private var showTiers = false
    @State private var openChannels: Set<String> = []
    @State private var info = false
    @State private var transfer = false

    private func fill(_ f: String) -> Color { f == "red" ? Cl.Colors.flash : f == "amber" ? Cl.Colors.glow : Cl.Colors.lume }
    private func toneColor(_ t: String) -> Color { t == "red" ? Cl.Colors.flash : t == "amber" ? Cl.Colors.glow : t == "ok" ? Cl.Colors.ok : t == "neutral" ? Cl.Colors.muted : Cl.Colors.lume }

    private func bar(_ pct: UInt32, _ color: Color, height: CGFloat = 8, track: Color = Cl.Colors.surface) -> some View {
        GeometryReader { g in
            ZStack(alignment: .leading) {
                Capsule().fill(track)
                Capsule().fill(color).frame(width: g.size.width * CGFloat(min(pct, 100)) / 100)
            }
        }.frame(height: height)
    }

    var body: some View {
        AdminPage {
            if let d = detail { content(d) }
            else if let error {
                ClText(error, Cl.Roles.bodySm, tone: .tertiary)
                ClButton("Try again", variant: .ghost, size: .sm) { tick += 1 }
            } else {
                Capsule().fill(Cl.Colors.surface).frame(height: 8)
                ClText("Loading storage…", Cl.Roles.caption, tone: .tertiary)
            }
        }
        .task(id: "\(server.serverId)-\(tick)") {
            error = nil
            do { detail = try await core.engine.serverStorageDetail(serverId: server.serverId) }
            catch { self.error = errorText(error) }
        }
        .onReceive(core.events) { e in
            if case .serversChanged = e, detail != nil { Task { if let d = try? await core.engine.serverStorageDetail(serverId: server.serverId) { detail = d } } }
        }
    }

    @ViewBuilder private func content(_ d: StorageDetailFfi) -> some View {
        if let g = d.grace { graceCard(g) }
        AdminCard(title: "Server Storage") {
            HStack { ClText("\(d.used) of \(d.limit)", Cl.Roles.bodyStrong); Spacer(); ClText("\(d.pct)% used", Cl.Roles.caption, tone: .tertiary) }
            bar(d.pct, fill(d.fill))
            ClText("Tier: \(d.tierLabel)", Cl.Roles.caption, tone: .secondary)
            if d.hasSplit { ClText("Saved messages \(d.saves) · Custom emojis \(d.emojis)", Cl.Roles.caption, tone: .tertiary) }
            if !d.warning.isEmpty {
                HStack(alignment: .top, spacing: 8) { ClIconView(icon: .warning, size: 16, color: Cl.Colors.glow); ClText(d.warning, Cl.Roles.caption, tone: .secondary) }
            }
        }
        AdminCard(title: "Storage tiers") {
            // srv-settings: the explanation reads full width; the tier table opens from its own row (an (i) floated beside the paragraph).
            ClText(d.tierNote, Cl.Roles.caption, tone: .tertiary)
            Button { showTiers.toggle() } label: {
                HStack {
                    ClText(showTiers ? "Hide the tiers" : "See every tier", Cl.Roles.label, tone: .accent)
                    Spacer(minLength: 8)
                    ClIconView(icon: .chevronDown, size: 14, color: Cl.Colors.lume).rotationEffect(.degrees(showTiers ? 180 : 0))
                }
                .frame(minHeight: 44).contentShape(Rectangle())
            }.buttonStyle(.plain)
            if showTiers {
                ForEach(d.tiers, id: \.label) { t in
                    HStack(spacing: 10) {
                        Group { if t.current { ClIconView(icon: .check, size: 14, color: Cl.Colors.lume) } else { Circle().fill(t.unlocked ? Cl.Colors.muted : Cl.Colors.faint).frame(width: 6, height: 6) } }.frame(width: 16)
                        ClText(t.label, t.current ? Cl.Roles.bodyStrong : Cl.Roles.bodySm, tone: t.current ? .body : .tertiary)
                        Spacer()
                        ClText(t.quota, t.current ? Cl.Roles.bodyStrong : Cl.Roles.bodySm, tone: t.current ? .body : .tertiary)
                    }
                    .padding(.horizontal, 10).padding(.vertical, 8)
                    .background(t.current ? Cl.Colors.lumeTint : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                }
                ClText("Your server has \(d.memberCount) member\(d.memberCount == 1 ? "" : "s").", Cl.Roles.caption, tone: .tertiary)
            }
        }
        if !d.channels.isEmpty {
            AdminCard(title: "By channel") {
                ForEach(d.channels, id: \.channelId) { c in
                    VStack(spacing: 0) {
                        Button {
                            if openChannels.contains(c.channelId) { openChannels.remove(c.channelId) } else { openChannels.insert(c.channelId) }
                        } label: {
                            HStack(spacing: 8) {
                                ClIconView(icon: .hash, size: 14, color: Cl.Colors.faint)
                                ClText(c.name, Cl.Roles.bodyStrong).lineLimit(1)
                                Spacer(minLength: 4)
                                ClText(c.savesLabel, Cl.Roles.caption, tone: .tertiary)
                                ClText(c.total, Cl.Roles.caption, tone: .secondary)
                            }.padding(.horizontal, 10).frame(minHeight: 48)
                        }.buttonStyle(.plain)
                        if openChannels.contains(c.channelId) {
                            VStack(alignment: .leading, spacing: 8) {
                                bar(c.pct, Cl.Colors.glow, height: 4)
                                HStack(spacing: 8) {
                                    VStack(alignment: .leading, spacing: 2) { ClText("Messages", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true); ClText(c.messages, Cl.Roles.bodyStrong); ClText(c.textSaves, Cl.Roles.caption, tone: .tertiary) }
                                        .padding(8).frame(maxWidth: .infinity, alignment: .leading).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 8))
                                    VStack(alignment: .leading, spacing: 2) { ClText("Attachments", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true); ClText(c.attachments, Cl.Roles.bodyStrong); ClText(c.files, Cl.Roles.caption, tone: .tertiary) }
                                        .padding(8).frame(maxWidth: .infinity, alignment: .leading).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 8))
                                }
                                ClText("To free space, open the channel and long-press messages to remove server saves individually.", Cl.Roles.caption, tone: .tertiary)
                            }.padding(10)
                        }
                    }
                    .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Cl.Colors.surface, lineWidth: 1))
                }
            }
        }
        if d.empty { ClText("No server saves yet. Long-press a channel message and choose “Save to server” to keep it permanently.", Cl.Roles.bodySm, tone: .tertiary).padding(.vertical, 6) }
    }

    @ViewBuilder private func graceCard(_ g: StorageGraceFfi) -> some View {
        let tone = toneColor(g.tone)
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 10) {
                ClIconView(icon: .storage, size: 18, color: tone)
                VStack(alignment: .leading, spacing: 4) {
                    if !g.headline.isEmpty { ClText(g.headline, Cl.Roles.bodyStrong); if !g.until.isEmpty { ClText(g.until, Cl.Roles.caption, tone: .tertiary) } }
                    if !g.lead.isEmpty { ClText(g.lead, Cl.Roles.bodyStrong) }
                    ClText(g.text, Cl.Roles.bodySm, tone: .secondary)
                }
            }
            if !g.usageLine.isEmpty {
                VStack(alignment: .leading, spacing: 4) { bar(g.fitPct, Cl.Colors.lume, height: 6, track: Cl.Colors.flash.opacity(0.35)); ClText(g.usageLine, Cl.Roles.caption, tone: .tertiary) }
            }
            if !g.actions.isEmpty || g.canFreeSpace {
                HStack(spacing: 8) {
                    ForEach(Array(g.actions.filter { StorePolicy.allowsAction($0) }.enumerated()), id: \.offset) { i, a in
                        if a == "transfer" && g.noProMembers { ClText("No members have Pro yet", Cl.Roles.caption, tone: .tertiary) }
                        else {
                            ClButton(a == "keep_pro" ? "Keep Pro" : a == "resubscribe" ? "Subscribe again" : a == "transfer" ? "Transfer ownership" : "Learn more",
                                     variant: i == 0 && a != "learn_more" ? (g.tone == "red" ? .danger : .primary) : .ghost, size: .sm) {
                                if a == "transfer" { transfer = true } else if a == "learn_more" { info.toggle() } else { openExternalLink("https://cipherline.chat/account") }
                            }
                        }
                    }
                    if g.canFreeSpace { ClButton("Manage emojis", variant: .ghost, size: .sm) { onOpenEmojis() } }
                }
            }
            if g.canFreeSpace { ClText("To free space, remove custom emojis, or unsave messages from their channel (long-press a message). The breakdown below shows where the space goes.", Cl.Roles.caption, tone: .tertiary) }
            if info { ClText("A server's saved storage is capped by its owner's plan: 25 MB for a free owner. Over that, the server has 60 days to move to a Pro owner, have its owner resubscribe, or free space — nothing is removed or added during that time. At the deadline the oldest custom emojis go first, then the oldest saved messages, until it is back to 25 MB. Ordinary messages aren't affected.", Cl.Roles.caption, tone: .tertiary) }
        }
        .padding(14).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(tone.opacity(0.55), lineWidth: 1))
        .sheet(isPresented: $transfer) { ClPopupHost { TransferServerSheet(server: server) { transfer = false }.presentationDetents([.large]) } }
    }
}
