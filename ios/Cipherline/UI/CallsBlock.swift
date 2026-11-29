import SwiftUI
import UIKit

// The Calls block — iOS twin of Android ui/CallsBlock.kt (dividers-roles lane, owner 2026-11-19:
// "Dividers in the call view don't show up at all"). Desktop's Calls panel is its own list: Calls
// categories (ordinary or DIVIDER categories) with Calls channels and Calls dividers (`list_kind:
// calls`). The phone keeps every call channel in ONE block at the bottom of the server list and draws
// it row by row from the core (`ChannelTreeFfi.callsRows`). Long-press (context menu) = the row's menu.
// Compiled in ios-round-6 (B).

/// The default server layout seeds an ordinary Calls category literally named "Calls": drawn under the block's own
/// "Calls" header it printed the label twice. The block header stands for it (its channels sit right under the
/// block, and the block's collapse covers them), so that one header row is not drawn. A category with another name
/// or a divider look is a real second heading and stays.
func callsHeaderAbsorbed(_ c: CategoryFfi) -> Bool {
    c.headerStyle == nil && c.name.trimmingCharacters(in: .whitespacesAndNewlines).caseInsensitiveCompare("Calls") == .orderedSame
}

/// Is this Calls row drawn? A collapsed block / Calls category still shows the channel you are in.
@MainActor func callsRowShown(_ r: CallsRowFfi, tree: ChannelTreeFfi, collapsed: Set<String>, blockCollapsed: Bool) -> Bool {
    if let h = r.header, callsHeaderAbsorbed(h) { return false }
    // An absorbed category has no header to expand, so a stale collapsed flag on it must not hide its rows.
    let hidden = Set(tree.callsRows.compactMap(\.header).filter(callsHeaderAbsorbed).map(\.categoryId))
    let inCollapsed = r.header == nil && r.section.map { collapsed.contains($0) && !hidden.contains($0) } == true
    let mine = r.channel.map { CallManager.shared.isMyCallChannel($0.channelId) } == true
    return !((blockCollapsed || inCollapsed) && !mine)
}

/// A Calls category header (desktop CategoryHeading in the Calls panel): tap collapses.
struct CallsCategoryHeader: View {
    let cat: CategoryFfi
    let collapsed: Bool
    let onToggle: () -> Void
    var body: some View {
        Button(action: onToggle) {
            CategoryHeading(cat: cat, collapsed: collapsed, rollup: nil, icon: ChannelIcons.all[cat.iconName ?? ""] ?? .volume)
                .padding(.leading, cat.headerStyle != nil ? 8 : 14).padding(.trailing, cat.headerStyle != nil ? 6 : 14)
                .padding(.top, cat.headerStyle != nil ? 8 : 14).padding(.bottom, 4)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(cat.name), Calls category, \(collapsed ? "collapsed" : "expanded")")
        .accessibilityAddTraits(.isHeader)
    }
}

/// A Calls divider: purely visual for members; managers get its menu on a long-press.
struct CallsDividerRow: View {
    let row: CallsRowFfi
    var body: some View {
        let d = row.divider!
        DividerVisual(style: d.style, label: d.label, emoji: nil, color: d.drawColor)
            .padding(.horizontal, 6)
            .overlay(alignment: .trailing) { if row.faded { Image(systemName: "eye.slash").font(.system(size: 11)).foregroundStyle(Cl.Colors.faint).padding(.trailing, 6) } }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(d.a11y + (row.faded ? ", members only see it next to a channel they can see" : ""))
    }
}

/// Hold a Calls channel (desktop's Calls-channel context menu) or a voice channel (desktop's voice row
/// menu). Managers also get settings, Move… (Calls channels) and delete. UX gates only.
@MainActor @ViewBuilder func callsChannelMenu(serverId: String, c: ChannelFfi, canManage: Bool, movable: Bool, onEdit: @escaping () -> Void, onMove: @escaping () -> Void, onDelete: @escaping () -> Void) -> some View {
    let huddle = c.kind == "huddle"
    let info = Core.shared.engine.callsChannelInfo(serverId: serverId, channelId: c.channelId)
    if huddle {
        let canJoin = info?.canJoin ?? true
        let canStart = canJoin && (info?.canStart ?? true) && info?.atCallLimit != true
        if canStart { Button { CallManager.shared.startHuddle(serverId: serverId, huddleId: c.channelId, channelName: c.name) } label: { Label("Start a new call", systemImage: "phone.arrow.up.right") } }
        else if canJoin { Button {} label: { Label(info?.atCallLimit == true ? "Start a new call (call limit reached)" : "Start a new call (you don't have permission)", systemImage: "phone") }.disabled(true) }
    } else if info?.canJoin != false {
        if CallManager.shared.isMyCallChannel(c.channelId) { Button { CallManager.shared.leave() } label: { Label("Disconnect", systemImage: "phone.down") } }
        else { Button { CallManager.shared.joinVoice(serverId: serverId, channelId: c.channelId, name: c.name) } label: { Label("Join Voice", systemImage: "speaker.wave.2") } }
    }
    muteMenuItems(id: c.channelId, noun: "Channel")   // timed mute (desktop shows it on Calls and voice rows too)
    Button { UIPasteboard.general.string = c.channelId } label: { Label("Copy Channel ID", systemImage: "doc.on.doc") }
    if canManage {
        Button(action: onEdit) { Label(huddle ? "Edit Calls channel" : "Voice channel settings", systemImage: "slider.horizontal.3") }
        if movable { Button(action: onMove) { Label("Move to…", systemImage: "arrow.up.arrow.down") } }
        Button(role: .destructive, action: onDelete) { Label(huddle ? "Delete Calls channel" : "Delete channel", systemImage: "trash") }
    }
}

/// "Move to…" for a Calls channel / Calls divider (desktop drags; `planCallsDrop`).
struct CallsMoveSheet: View {
    let serverId: String
    let tree: ChannelTreeFfi
    let key: String
    let onDone: () -> Void
    @State private var error: String?
    private struct Target: Identifiable { let id = UUID(); let label: String; let over: String?; let to: String?; let icon: ClIcon }
    var body: some View {
        let row = tree.callsRows.first { $0.key == key }
        let here = row?.section
        let siblings = tree.callsRows.filter { $0.header == nil && $0.section == here && ($0.divider != nil || $0.channel?.kind == "huddle") }
        let at = siblings.firstIndex { $0.key == key } ?? -1
        var targets: [Target] = []
        if at > 0 { targets.append(Target(label: "Move up", over: siblings[at - 1].key, to: here, icon: .chevronUp)) }
        if at >= 0 && at < siblings.count - 1 { targets.append(Target(label: "Move down", over: siblings[at + 1].key, to: here, icon: .chevronDown)) }
        if here != nil { targets.append(Target(label: "To the top of Calls", over: nil, to: nil, icon: .chevronRight)) }
        for c in tree.callsRows.compactMap(\.header) where c.categoryId != here { targets.append(Target(label: "Into \(c.name)", over: nil, to: c.categoryId, icon: .chevronRight)) }
        let title = row?.channel?.name ?? row?.divider?.label.map { "Divider · \($0)" } ?? "divider"
        return VStack(alignment: .leading, spacing: 6) {
            ClText("Move \(title)", Cl.Roles.sectionLabel, tone: .tertiary).padding(.leading, 8)
            if let error { ClText(error, Cl.Roles.caption, tone: .careful).padding(.leading, 8) }
            if targets.isEmpty { ClText("There's nowhere else this can go.", Cl.Roles.caption, tone: .tertiary).padding(8) }
            ForEach(targets) { t in
                Button {
                    Task {
                        do { _ = try await Core.shared.engine.applyCallsDrop(serverId: serverId, drag: key, over: t.over, to: t.to); onDone() }
                        catch { self.error = errorText(error) }
                    }
                } label: {
                    HStack(spacing: 14) {
                        ClIconView(icon: t.icon, size: 20, color: Cl.Colors.muted)
                        ClText(t.label, Cl.Roles.actionItem)
                        Spacer()
                    }
                    .frame(minHeight: 48).padding(.horizontal, 8).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(16)
        .presentationDetents([.medium, .large])
    }
}
