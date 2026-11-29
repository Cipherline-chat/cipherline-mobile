import SwiftUI

// srv-settings #161 (twin of Android ui/ChannelPicker.kt): a server setting that names ONE channel shows a compact
// field; a tap opens a searchable picker grouped by category in the channel list's order (top-level channels, each
// category, then its sub-categories as "Parent › Sub"). A LazyVStack, so 500+ channels stay instant.

struct ChannelPickGroup: Identifiable {
    let id: String
    let label: String?
    var channels: [ChannelFfi]
}

/// The channels of `layout` passing `filter`, grouped and ordered as the channel list shows them.
func channelPickGroups(_ layout: ServerLayoutFfi?, filter: (ChannelFfi) -> Bool) -> [ChannelPickGroup] {
    guard let l = layout else { return [] }
    let cats = l.categories
    let known = Set(cats.map(\.categoryId))
    var byCat: [String: [ChannelFfi]] = [:]
    var top: [ChannelFfi] = []
    for c in l.channels where filter(c) {
        if let id = c.categoryId, known.contains(id) { byCat[id, default: []].append(c) } else { top.append(c) }
    }
    var out: [ChannelPickGroup] = []
    if !top.isEmpty { out.append(ChannelPickGroup(id: "top", label: nil, channels: top)) }
    var seen = Set<String>()
    for t in topLevelCategories(cats) {
        seen.insert(t.categoryId)
        if let ch = byCat[t.categoryId] { out.append(ChannelPickGroup(id: t.categoryId, label: categoryPickLabel(cats, t), channels: ch)) }
        for s in subcategoriesOf(cats, t.categoryId) where seen.insert(s.categoryId).inserted {
            if let ch = byCat[s.categoryId] { out.append(ChannelPickGroup(id: s.categoryId, label: categoryPickLabel(cats, s), channels: ch)) }
        }
    }
    for c in cats where !seen.contains(c.categoryId) {
        if let ch = byCat[c.categoryId] { out.append(ChannelPickGroup(id: c.categoryId, label: categoryPickLabel(cats, c), channels: ch)) }
    }
    return out
}

/// `groups` narrowed to channels whose name (or category label) contains `query`; a category match keeps its whole group.
func filterChannelPickGroups(_ groups: [ChannelPickGroup], _ query: String) -> [ChannelPickGroup] {
    var q = query.trimmingCharacters(in: .whitespaces)
    if q.hasPrefix("#") { q.removeFirst(); q = q.trimmingCharacters(in: .whitespaces) }
    if q.isEmpty { return groups }
    return groups.compactMap { g in
        if let l = g.label, l.localizedCaseInsensitiveContains(q) { return g }
        let ch = g.channels.filter { $0.name.localizedCaseInsensitiveContains(q) }
        return ch.isEmpty ? nil : ChannelPickGroup(id: g.id, label: g.label, channels: ch)
    }
}

/// The compact field: the chosen channel (or `noneLabel`) with a chevron; a tap opens `ChannelPickerSheet`.
struct ChannelPickerField: View {
    let title: String
    let layout: ServerLayoutFfi?
    let selectedId: String?
    let noneLabel: String?
    let filter: (ChannelFfi) -> Bool
    let onPick: (String?) -> Void
    @State private var open = false
    var body: some View {
        let current = layout?.channels.first { $0.channelId == selectedId }
        let label: String = {
            if selectedId == nil { return noneLabel ?? "Choose a channel" }
            if let current { return "#\(current.name)" }
            return layout == nil ? "Loading…" : "Unknown channel"
        }()
        SdPickerField(value: label, label: title, open: open, leading: selectedId != nil ? .hash : nil, dim: selectedId == nil) { open = true }
            .sheet(isPresented: $open) {
                ClPopupHost {
                    ChannelPickerSheet(title: title, layout: layout, selectedId: selectedId, noneLabel: noneLabel, filter: filter) { id in onPick(id); open = false }
                        .presentationDetents([.large]).presentationDragIndicator(.visible)
                }
            }
    }
}

struct ChannelPickerSheet: View {
    let title: String
    let layout: ServerLayoutFfi?
    let selectedId: String?
    let noneLabel: String?
    let filter: (ChannelFfi) -> Bool
    let onPick: (String?) -> Void
    @State private var q = ""
    @State private var all: [ChannelPickGroup] = []

    var body: some View {
        let shown = filterChannelPickGroups(all, q)
        let total = all.reduce(0) { $0 + $1.channels.count }
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                ClText(title, Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
                Spacer()
                if total > 0 { ClText("\(total) channels", Cl.Roles.caption, tone: .tertiary) }
            }
            .padding(.horizontal, 6)
            ClSearchField(text: $q, placeholder: "Search channels")
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        Color.clear.frame(height: 0).id("top")
                        if let noneLabel, q.trimmingCharacters(in: .whitespaces).isEmpty {
                            choice(noneLabel, on: selectedId == nil, icon: .bellOff) { onPick(nil) }
                        }
                        ForEach(shown) { g in ClTracked {
                            if let l = g.label {
                                ClText(l, Cl.Roles.sectionLabel, tone: .tertiary, lines: 1, uppercase: true)
                                    .padding(.leading, 12).padding(.top, 14).padding(.bottom, 4).accessibilityAddTraits(.isHeader)
                            }
                            ForEach(g.channels, id: \.channelId) { c in choice(c.name, on: c.channelId == selectedId, icon: .hash) { onPick(c.channelId) }.id(c.channelId) }
                        }             }
                        if shown.isEmpty {
                            ClText(total == 0 ? "No channels to choose from." : "No channels match “\(q.trimmingCharacters(in: .whitespaces))”.", Cl.Roles.bodySm, tone: .tertiary)
                                .padding(.horizontal, 12).padding(.vertical, 20)
                        }
                    }
                    .padding(.bottom, 12)
                }
                .scrollDismissesKeyboard(.interactively)
                .onChange(of: q) { _ in proxy.scrollTo("top", anchor: .top) }
                // Opens ON the current channel (centred), not at the top of a 500-channel list.
                .onAppear { if let id = selectedId { DispatchQueue.main.async { proxy.scrollTo(id, anchor: .center) } } }
            }
        }
        .padding(.horizontal, 14).padding(.top, 18)
        .onAppear { if all.isEmpty { all = channelPickGroups(layout, filter: filter) } }
    }

    private func choice(_ label: String, on: Bool, icon: ClIcon, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                ClIconView(icon: icon, size: 16, color: on ? Cl.Colors.lume : Cl.Colors.faint)
                ClText(label, Cl.Roles.bodyStrong, tone: on ? .accent : .body, lines: 1).frame(maxWidth: .infinity, alignment: .leading)
                if on { ClIconView(icon: .check, size: 15, color: Cl.Colors.lume, strokeWidth: 2.6) } else { Color.clear.frame(width: 15, height: 15) }
            }
            .padding(.horizontal, 12).frame(minHeight: 48)
            .background(on ? Cl.Colors.lume.opacity(0.1) : .clear, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay { if on { RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Cl.Colors.lume.opacity(0.45), lineWidth: 1) } }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? [.isSelected] : [])
    }
}
