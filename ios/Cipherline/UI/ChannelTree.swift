import SwiftUI

// Sub-categories + dividers in the server channel list — the iOS twin of Android ChannelTree.kt
// (monorepo branch `channel-subcategories-dividers`; core `server_channel_tree`, channel_layout.rs).
// WRITTEN BLIND (the Mac was unreachable): never compiled or run. iOS has no drag here; reordering
// and moving go through "Move…" (core `layout_move_targets`), which is also the VoiceOver path.

private let subRole = Cl.TypeRole(postScriptName: "Fredoka-Medium", size: 14, lineHeight: 18, tracking: 0)
private let dividerRole = Cl.TypeRole(postScriptName: "JetBrainsMono-SemiBold", size: 10.5, lineHeight: 14, tracking: 1.26)
private let dividerDisplayRole = Cl.TypeRole(postScriptName: "Fredoka-SemiBold", size: 13, lineHeight: 17, tracking: 0)

func hexColor(_ hex: String?) -> Color? {
    guard let hex, hex.count == 7, hex.hasPrefix("#"), let v = UInt64(hex.dropFirst(), radix: 16) else { return nil }
    return Color(.sRGB, red: Double((v >> 16) & 0xff) / 255, green: Double((v >> 8) & 0xff) / 255, blue: Double(v & 0xff) / 255, opacity: 1)
}

func subName(_ c: CategoryFfi) -> String { (c.iconEmoji.map { "\($0) " } ?? "") + c.name }

/// Every text channel under a category or sub-category (desktop `channelsUnder`).
func channelsUnder(_ tree: ChannelTreeFfi, _ categoryId: String) -> [ChannelFfi] {
    if let c = tree.categories.first(where: { $0.category.categoryId == categoryId }) {
        return c.items.flatMap { i -> [ChannelFfi] in
            if let ch = i.leaf?.channel { return [ch] }
            return i.sub?.items.compactMap(\.channel) ?? []
        }
    }
    for c in tree.categories { for i in c.items { if let s = i.sub, s.category.categoryId == categoryId { return s.items.compactMap(\.channel) } } }
    return []
}

func treeCategory(_ t: ChannelTreeFfi, _ id: String) -> CategoryFfi? {
    t.categories.first { $0.category.categoryId == id }?.category ?? t.categories.flatMap { $0.items.compactMap { $0.sub?.category } }.first { $0.categoryId == id }
}

func treeKeyLabel(_ t: ChannelTreeFfi, _ key: String) -> String {
    func leaf(_ l: LayoutLeafFfi) -> String { l.channel.map { "# \($0.name)" } ?? (l.divider?.label.map { "Divider · \($0)" } ?? "Divider") }
    if let l = t.top.first(where: { $0.key == key }) { return leaf(l) }
    for c in t.categories {
        if c.key == key { return c.category.name }
        for i in c.items {
            if let l = i.leaf, l.key == key { return leaf(l) }
            if let s = i.sub { if s.key == key { return subName(s.category) }; if let l = s.items.first(where: { $0.key == key }) { return leaf(l) } }
        }
    }
    return ""
}

/// `ChannelDividerVisual` (desktop ChannelDividerRow.tsx, 2026-11-16 round) — twin of Android
/// ChannelTree.kt `DividerVisual`. The label is drawn EXACTLY as typed (no sparkles, no capitals):
/// label = centred between fading rules (mono); header = left, one rule to the edge (display face);
/// pill = capsule on a rule; text = tinted text only. line / dots / space; unknown = line.
/// `emoji` is ignored (free divider emoji are retired; an emoji lives in the label).
struct DividerVisual: View {
    let style: String
    let label: String?
    let emoji: String?
    let color: String
    var compact = false
    var body: some View {
        let c = hexColor(color) ?? Cl.Colors.glow
        let text = (label?.isEmpty == false) ? label : nil
        switch style {
        case "label":
            let rule = LinearGradient(colors: [.clear, c.opacity(0.55), .clear], startPoint: .leading, endPoint: .trailing)
            HStack(spacing: 10) {
                Rectangle().fill(rule).frame(minWidth: 12, maxHeight: 1)
                if let text {
                    ClText(text, dividerRole, color: c, lines: 1).layoutPriority(1)
                    Rectangle().fill(rule).frame(minWidth: 12, maxHeight: 1)
                }
            }
            .padding(.horizontal, 8).padding(.top, compact ? 4 : 14).padding(.bottom, compact ? 4 : 6)
        case "header":
            HStack(spacing: 8) {
                if let text { ClText(text, dividerDisplayRole, color: c, lines: 1).layoutPriority(1) }
                Rectangle().fill(LinearGradient(colors: [c.opacity(0.6), c.opacity(0.08)], startPoint: .leading, endPoint: .trailing)).frame(minWidth: 12, maxHeight: 1)
            }
            .padding(.horizontal, 10).padding(.top, compact ? 4 : 12).padding(.bottom, compact ? 4 : 5)
        case "pill":
            HStack(spacing: 8) {
                Rectangle().fill(c.opacity(0.35)).frame(minWidth: 10, maxHeight: 1)
                if let text {
                    ClText(text, dividerRole, color: c, lines: 1)
                        .padding(.horizontal, 10).padding(.vertical, 2)
                        .background(c.opacity(0.14), in: Capsule()).overlay(Capsule().stroke(c.opacity(0.45), lineWidth: 1))
                        .layoutPriority(1)
                    Rectangle().fill(c.opacity(0.35)).frame(minWidth: 10, maxHeight: 1)
                }
            }
            .padding(.horizontal, 8).padding(.top, compact ? 4 : 12).padding(.bottom, compact ? 4 : 6)
        case "text":
            ClText(text ?? "", dividerDisplayRole, color: c, lines: 1).frame(maxWidth: .infinity)
                .padding(.horizontal, 8).padding(.top, compact ? 6 : 12).padding(.bottom, compact ? 4 : 5)
        case "dots": Text("•  •  •").font(.system(size: 10)).foregroundStyle(Cl.Colors.faint).frame(maxWidth: .infinity).padding(.vertical, compact ? 4 : 6)
        case "space":
            if compact { RoundedRectangle(cornerRadius: 5).stroke(Cl.Colors.border, style: StrokeStyle(lineWidth: 1, dash: [4, 3])).frame(height: 24) }
            else { Color.clear.frame(height: 14) }
        default: Rectangle().fill(Cl.Colors.border).frame(height: 1).padding(.horizontal, compact ? 6 : 10).padding(.vertical, compact ? 12 : 10)
        }
    }
}

/// Desktop CategoryHeading — the inside of a TOP-LEVEL category header (list + Calls block): an
/// ordinary category's uppercase label + chevron, or a DIVIDER CATEGORY's divider (its name as the
/// label, in its colour) with a chevron in that colour. Twin of Android `CategoryHeading`.
struct CategoryHeading: View {
    let cat: CategoryFfi
    let collapsed: Bool
    let rollup: HeaderRollupFfi?
    var icon: ClIcon? = nil
    @Environment(\.mutedSets) private var mutedSets
    var body: some View {
        if let look = cat.headerStyle {
            let c = hexColor(cat.headerDrawColor) ?? Cl.Colors.glow
            HStack(spacing: 5) {
                ClIconView(icon: .chevronDown, size: 14, color: c.opacity(0.85)).rotationEffect(.degrees(collapsed ? -90 : 0))
                DividerVisual(style: look, label: cat.name, emoji: nil, color: cat.headerDrawColor, compact: true).frame(maxWidth: .infinity)
                RollupMark(rollup: rollup)
            }
        } else {
            HStack(spacing: 5) {
                if let icon { ClIconView(icon: icon, size: 12, color: Cl.Colors.faint) }
                let muted = mutedSets.categories.contains(cat.categoryId)
                ClText(cat.name, Cl.Roles.sectionLabel, tone: .tertiary, lines: 1, uppercase: true).opacity(muted ? 0.6 : 1)
                if muted { MutedGlyph(12) }
                ClIconView(icon: .chevronDown, size: 12, color: Cl.Colors.faint).rotationEffect(.degrees(collapsed ? -90 : 0))
                RollupMark(rollup: rollup)
                Spacer(minLength: 0)
            }
        }
    }
}

/// Desktop DividerFormDialog's style names, in its tile order.
let dividerStyleNames: [(String, String)] = [("label", "Centred"), ("header", "Header"), ("pill", "Pill"), ("text", "Text"), ("line", "Line"), ("dots", "Dots"), ("space", "Blank space")]

/// Style tiles (each a live preview); shared by the divider sheet (all seven) and a category's divider look (the four label styles).
struct DividerStyleTiles: View {
    let styles: [(String, String)]
    @Binding var selected: String
    let color: String
    var sample = "Label"
    var body: some View {
        LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: 10) {
            ForEach(styles, id: \.0) { id, name in ClTracked {
                Button { selected = id } label: {
                    VStack(alignment: .leading, spacing: 4) {
                        DividerVisual(style: id, label: isLabelDividerStyle(style: id) ? sample : nil, emoji: nil, color: color, compact: true).frame(minHeight: 26)
                        ClText(name, Cl.Roles.caption, tone: selected == id ? .body : .tertiary).padding(.leading, 4)
                    }
                    .padding(8).frame(maxWidth: .infinity, minHeight: 64, alignment: .leading)
                    .background(Cl.Colors.abyss, in: RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(selected == id ? Cl.Colors.lume : Cl.Colors.border, lineWidth: selected == id ? 2 : 1))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(name) style").accessibilityAddTraits(selected == id ? .isSelected : [])
            }}
        }
    }
}

/// The colour presets + a custom `#rrggbb` (desktop LayoutColorPicker); nil = Glow gold (default).
struct DividerColorPicker: View {
    @Binding var color: String?
    @State private var customHex = ""
    private let presets = dividerColorPresets()
    var body: some View {
        let def = presets.first ?? "#ffc94d"
        HStack(spacing: 6) {
            ForEach(presets, id: \.self) { hex in
                Button { color = hex == def ? nil : hex } label: {
                    Circle().fill(hexColor(hex) ?? Cl.Colors.glow).frame(width: 26, height: 26)
                        .overlay(Circle().stroke((color ?? def) == hex ? Cl.Colors.text : .clear, lineWidth: 2)).frame(width: 34, height: 34)
                }
                .buttonStyle(.plain).accessibilityLabel("Colour \(hex)\(hex == def ? " (default)" : "")")
            }
        }
        // A custom colour: the app's own inline colour picker (DesignSystem/ClColourPicker.swift, as the profile colours;
        // desktop's ColourSwatchButton), stored as desktop stores it (strict #rrggbb via normalizeDividerColor).
        ClColourPicker(hex: Binding(get: { color ?? def }, set: { h in if let n = normalizeDividerColor(value: h) { color = n == def ? nil : n; customHex = n } }), label: "Divider colour")
        if color != nil { ClButton("Default", variant: .link, size: .sm) { color = nil } }
        HStack(spacing: 8) {
            ClInput(text: $customHex, placeholder: "Custom #rrggbb")
            ClButton("Use", variant: .ghost, size: .sm, enabled: normalizeDividerColor(value: customHex.trimmingCharacters(in: .whitespaces)) != nil) {
                color = normalizeDividerColor(value: customHex.trimmingCharacters(in: .whitespaces))
            }
        }
    }
}

/// A collapsed header's rollup: a dot (mention / unread / quiet) and a count.
struct RollupMark: View {
    let rollup: HeaderRollupFfi?
    var body: some View {
        if let r = rollup {
            HStack(spacing: 5) {
                Circle().fill(r.kind == 2 ? Cl.Colors.flash : r.kind == 1 ? Cl.Colors.lume : Cl.Colors.faint).frame(width: 7, height: 7)
                if r.count > 0 { Text(r.count > 99 ? "99+" : "\(r.count)").font(.custom("JetBrainsMono-Regular", fixedSize: 10)).foregroundStyle(Cl.Colors.faint) }
            }
            .accessibilityHidden(true)
        }
    }
}

func rollupWords(_ r: HeaderRollupFfi?) -> String {
    guard let r else { return "" }
    return r.kind == 2 ? ", \(r.count) mention\(r.count == 1 ? "" : "s")" : r.kind == 1 ? ", unread" : ""
}

/// A sub-category header: chevron, emoji, Fredoka name, rollup; indented with the block's guide line.
struct SubcategoryHeader: View {
    let category: CategoryFfi
    let collapsed: Bool
    let rollup: HeaderRollupFfi?
    let canManage: Bool
    let onToggle: () -> Void
    /// The Add menu's actions + server (CreateMenu.swift).
    let serverId: String
    let act: TreeActions
    var body: some View {
        HStack(spacing: 0) {
            Button(action: onToggle) {
                HStack(spacing: 6) {
                    ClIconView(icon: collapsed ? .chevronRight : .chevronDown, size: 12, color: Cl.Colors.faint)
                    if let g = ChannelIcons.all[category.iconName ?? ""] { ClIconView(icon: g, size: 14, color: collapsed ? Cl.Colors.faint : Cl.Colors.muted) }
                    else if let e = category.iconEmoji { Text(e).font(.system(size: 14)) }
                    ClText(category.name, subRole, color: collapsed ? Cl.Colors.faint : Cl.Colors.muted, lines: 1)
                    RollupMark(rollup: collapsed ? rollup : nil)
                    Spacer(minLength: 0)
                }
                .padding(.leading, 8).padding(.trailing, 10).padding(.top, 8).padding(.bottom, 4).frame(minHeight: 44).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(category.name), sub-category\(rollupWords(collapsed ? rollup : nil))")
            .accessibilityValue(collapsed ? "Collapsed" : "Expanded")
            if canManage { CreatePlusButton(serverId: serverId, where_: "cat:\(category.categoryId)", name: category.name, act: act, size: 15, color: Cl.Colors.faint, frame: 44) }
        }
        .subGuide()
    }
}

extension View {
    /// Indent + the guide line of a sub-category block (consecutive rows join into one rule).
    func subGuide() -> some View {
        self.padding(.leading, 16).overlay(alignment: .leading) { Rectangle().fill(Cl.Colors.border).frame(width: 1).padding(.leading, 16) }
    }
}

/// What the list's menus open.
struct TreeActions {
    var createChannel: (String?) -> Void
    var createCategory: () -> Void
    var createSub: (String) -> Void
    var addDivider: (String?) -> Void
    var editCategory: (CategoryFfi, Bool) -> Void
    var editDivider: (DividerFfi) -> Void
    var move: (String) -> Void
    var delete: (CategoryFfi) -> Void
    var deleteDivider: (DividerFfi) -> Void
    var organise: () -> Void = {}
    var createCallsChannel: (String?) -> Void = { _ in }
    var createCallsCategory: () -> Void = {}
    /// A divider in the Calls block: at its top (nil) or in a Calls category.
    var addCallsDivider: (String?) -> Void = { _ in }
}

/// Hold a category or sub-category (channel flows): Mark as Read and Copy ID for everyone; managers add
/// here, open its settings, Organise, delete. Moving / nesting live in Organise and in "Sits in".
@MainActor @ViewBuilder func categoryMenu(serverId: String, tree: ChannelTreeFfi, cat: CategoryFfi, act: TreeActions) -> some View {
    let calls = cat.kind == "huddle"
    // A Calls category is never in the text tree: it is top-level, not a sub-category.
    let isSub = !calls && !tree.categories.contains { $0.category.categoryId == cat.categoryId }
    let noun = isSub ? "Sub-category" : "Category"
    let inside = channelsUnder(tree, cat.categoryId)
    if inside.contains(where: { $0.unread > 0 || $0.mentions > 0 }) {
        Button { inside.forEach { Core.shared.engine.markChannelRead(channelId: $0.channelId) } } label: { Label("Mark as Read", systemImage: "checkmark") }
    }
    muteMenuItems(id: cat.categoryId, noun: noun)   // desktop "Mute Category" / "Mute Sub-category" ▸ durations
    Button { UIPasteboard.general.string = cat.categoryId } label: { Label("Copy \(noun) ID", systemImage: "doc.on.doc") }
    if tree.canManage {
        // The same entries as the header's + (CreateMenu.swift).
        Section("Add here") { CreateMenuItemsFor(serverId: serverId, where_: "cat:\(cat.categoryId)", act: act) }
        Button { act.editCategory(cat, false) } label: { Label("\(noun) settings", systemImage: "slider.horizontal.3") }
        Button { act.organise() } label: { Label("Organise channels", systemImage: "arrow.up.arrow.down") }
        Button(role: .destructive) { act.delete(cat) } label: { Label("Delete \(noun)", systemImage: "trash") }
    }
}

/// "Move…": every place an item can go without dragging.
struct MoveSheet: View {
    let serverId: String
    let key: String
    let title: String
    let onDone: () -> Void
    @State private var targets: [MoveTargetFfi]?
    @State private var error: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ClText("Move \(title)", Cl.Roles.sectionLabel, tone: .tertiary).padding(.leading, 8)
            if let error { ClText(error, Cl.Roles.caption, tone: .careful).padding(.leading, 8) }
            if let targets {
                if targets.isEmpty { ClText("There's nowhere else this can go.", Cl.Roles.caption, tone: .tertiary).padding(8) }
                ForEach(targets, id: \.label) { t in
                    Button {
                        Task {
                            do { _ = try await Core.shared.engine.applyLayoutDrop(serverId: serverId, active: key, over: t.over, after: t.after); onDone() }
                            catch { self.error = errorText(error) }
                        }
                    } label: {
                        HStack(spacing: 14) {
                            ClIconView(icon: t.label == "Move up" ? .chevronUp : t.label == "Move down" ? .chevronDown : .chevronRight, size: 20, color: Cl.Colors.muted)
                            ClText(t.label, Cl.Roles.actionItem)
                            Spacer()
                        }
                        .frame(minHeight: 48).padding(.horizontal, 8).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            } else { ClText("Loading…", Cl.Roles.caption, tone: .tertiary).padding(8) }
        }
        .padding(16)
        .task { targets = Core.shared.engine.layoutMoveTargets(serverId: serverId, key: key) }
        .presentationDetents([.medium, .large])
    }
}

/// `calls` = a divider for the Calls block (`list_kind: calls`).
struct DividerEditTarget: Identifiable { let id = UUID(); let container: String?; let containerName: String?; let divider: DividerFfi?; var calls = false }

/// Desktop DividerFormDialog: style tiles with live previews, then (labelled) emoji + label + colour, a preview.
struct DividerEditorSheet: View {
    let server: ServerFfi
    let target: DividerEditTarget
    let onDismiss: () -> Void
    @State private var style: String
    @State private var label: String
    @State private var color: String?
    @State private var confirmDelete = false
    @State private var error: String?
    private let presets = dividerColorPresets()

    init(server: ServerFfi, target: DividerEditTarget, onDismiss: @escaping () -> Void) {
        self.server = server; self.target = target; self.onDismiss = onDismiss
        _style = State(initialValue: target.divider?.style ?? "label")
        _label = State(initialValue: target.divider?.label ?? "")
        _color = State(initialValue: target.divider?.color)
    }

    var body: some View {
        let d = target.divider
        let labelled = isLabelDividerStyle(style: style)
        let trimmed = label.trimmingCharacters(in: .whitespaces)
        let labelError = labelled ? dividerLabelError(label: trimmed) : nil
        let def = presets.first ?? "#ffc94d"
        let dirty = d == nil || style != d!.style || (labelled && ((trimmed.isEmpty ? nil : trimmed) != d!.label || color != d!.color))
        VStack(spacing: 0) {
            ClTopBar(title: d != nil ? "Edit divider" : "Add a divider", subtitle: (d != nil ? "Divider" : "New divider") + (target.containerName.map { " · in \($0)" } ?? ""), onBack: onDismiss) { EmptyView() }
            AdminPage {
                AdminCard(title: "Style") { DividerStyleTiles(styles: dividerStyleNames, selected: $style, color: color ?? def) }
                if labelled {
                    AdminCard(title: "Label") {
                        // Exactly as typed; an emoji goes in the label itself (free divider emoji are retired).
                        ClInput(text: $label, placeholder: "✨ Community (optional)")
                        if let labelError { ClText(labelError, Cl.Roles.caption, tone: .careful) }
                    }
                    AdminCard(title: "Colour") { DividerColorPicker(color: $color) }
                }
                AdminCard(title: "Preview") {
                    VStack(alignment: .leading, spacing: 0) {
                        ClText(target.calls ? "🔊 lounge" : "# announcements", Cl.Roles.bodySm, tone: .secondary).padding(.horizontal, 12).padding(.vertical, 4)
                        DividerVisual(style: style, label: labelled && !trimmed.isEmpty ? trimmed : nil, emoji: nil, color: color ?? def)
                        ClText(target.calls ? "🔊 squad" : "# general", Cl.Roles.bodySm, tone: .secondary).padding(.horizontal, 12).padding(.vertical, 4)
                    }
                    .padding(.vertical, 6).background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 10)).overlay(RoundedRectangle(cornerRadius: 10).stroke(Cl.Colors.border, lineWidth: 1))
                    ClText("Dividers are only decoration: nobody can post in one, and members only see it when they can see a channel next to it.", Cl.Roles.caption, tone: .tertiary)
                }
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                HStack(spacing: 8) {
                    if d != nil { ClButton("Delete", variant: .danger, size: .sm, icon: .delete) { confirmDelete = true } }
                    Spacer()
                    ClButton("Cancel", variant: .ghost, size: .sm) { onDismiss() }
                    ClButton(d != nil ? "Save" : "Add divider", size: .sm, enabled: labelError == nil && dirty) { submit(trimmed) }
                }
            }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .alert(d?.label.map { "Delete the \"\($0)\" divider?" } ?? "Delete this divider?", isPresented: $confirmDelete) {
            Button("Delete", role: .destructive) { Task { do { try await Core.shared.engine.deleteDivider(serverId: server.serverId, dividerId: d!.dividerId); onDismiss() } catch { self.error = errorText(error) } } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("Only the divider goes; channels stay where they are.") }
    }

    private func submit(_ trimmed: String) {
        let labelled = isLabelDividerStyle(style: style)
        let lb: String? = labelled && !trimmed.isEmpty ? trimmed : nil
        let co = labelled ? color : nil
        Task {
            do {
                if let d = target.divider { try await Core.shared.engine.updateDivider(serverId: server.serverId, dividerId: d.dividerId, style: style, label: lb, emoji: nil, color: co) }
                else { _ = try await Core.shared.engine.createDivider(serverId: server.serverId, container: target.container, style: style, label: lb, emoji: nil, color: co, calls: target.calls) }
                onDismiss()
            } catch { self.error = errorText(error) }
        }
    }
}

/// Desktop's category delete confirm, decided first (core `category_delete_check`): blocked = one "Got it".
struct CategoryDeleteGate: ViewModifier {
    let serverId: String
    @Binding var category: CategoryFfi?
    @State private var confirm: CategoryDeleteConfirmFfi?
    @State private var shown = false
    func body(content: Content) -> some View {
        content
            .onChange(of: category?.categoryId) { _ in
                guard let c = category else { return }
                Task {
                    confirm = (try? await Core.shared.engine.categoryDeleteCheck(serverId: serverId, categoryId: c.categoryId))
                        ?? CategoryDeleteConfirmFfi(title: "Delete \"\(c.name)\"?", message: "Channels inside will become uncategorized.", hint: nil, blocked: false)
                    shown = true
                }
            }
            .alert(confirm?.title ?? "", isPresented: $shown) {
                if confirm?.blocked == true { Button("Got it", role: .cancel) { category = nil } }
                else {
                    Button("Delete", role: .destructive) {
                        if let c = category { Task { try? await Core.shared.engine.deleteCategory(serverId: serverId, categoryId: c.categoryId) } }
                        category = nil
                    }
                    Button("Cancel", role: .cancel) { category = nil }
                }
            } message: { Text([confirm?.message, confirm?.hint].compactMap { $0 }.joined(separator: "\n\n")) }
    }
}
