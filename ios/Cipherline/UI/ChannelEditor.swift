import SwiftUI

/// Server Settings → Channels: the Organise list in place (channel-flows; ChannelFlows.swift). The
/// desktop-shaped ChannelEditorSheet / CategoryEditorSheet / OverrideEditor forms and the ▲▼ admin page
/// were REPLACED by the channel-flows pages (written blind).
struct ChannelsAdminPage: View {
    let server: ServerFfi
    // Owner 2026-11-20 (iPhone): "If I click the 3 dots on a category and select Settings it does nothing." This page is
    // pushed by the app's own page stack (clPush), which is NOT a NavigationStack, so every `navigationDestination` /
    // NavigationLink in Organise (category / channel settings and their sub-pages) was silently dropped. Its own stack
    // makes them work; the root keeps the page's ClTopBar (no second bar).
    var body: some View { NavigationStack { OrganiseView(server: server, embedded: true).toolbar(.hidden, for: .navigationBar) } }
}

struct ChannelEditTarget: Identifiable { let id = UUID(); let channel: ChannelFfi?; let categoryId: String?; let kind: String; var banner: String? = nil }
/// `parentId` = create a SUB-category of it; `permissions` = opened from "Edit Permissions" (access first).
struct CategoryEditTarget: Identifiable { let id = UUID(); let category: CategoryFfi?; var parentId: String? = nil; var permissions: Bool = false; var calls: Bool = false }

/// Top-level categories in order (a sub-category's parent is always one of these).
func topLevelCategories(_ all: [CategoryFfi]) -> [CategoryFfi] {
    all.filter { c in c.parentCategoryId == nil || c.parentCategoryId == c.categoryId || !all.contains { $0.categoryId == c.parentCategoryId } }
}
func subcategoriesOf(_ all: [CategoryFfi], _ parentId: String) -> [CategoryFfi] { all.filter { $0.parentCategoryId == parentId && $0.categoryId != parentId } }
/// Desktop picker label: "Parent › emoji Sub" for a sub-category.
func categoryPickLabel(_ all: [CategoryFfi], _ c: CategoryFfi) -> String {
    let own = (c.iconEmoji.map { "\($0) " } ?? "") + c.name
    if let p = c.parentCategoryId, p != c.categoryId, let parent = all.first(where: { $0.categoryId == p }) { return "\(parent.name) › \(own)" }
    return own
}

struct OverrideKey: Hashable {
    let kind: String, id: String, allow: UInt64, deny: UInt64
    init(_ o: OverrideFfi) { kind = o.targetKind; id = o.targetId; allow = o.allow; deny = o.deny }
}

/// In-memory clipboard for permission overrides (desktop `permClipboard.ts`): session state only,
/// shared by every open editor, bound to the server it was copied in. Not the system clipboard.
final class PermClipboard: ObservableObject {
    static let shared = PermClipboard()
    struct Role { let serverId: String; let label: String; let allow: UInt64; let deny: UInt64 }
    struct Whole { let serverId: String; let label: String; let draft: [OverrideFfi] }
    @Published var role: Role?
    @Published var whole: Whole?
}

/// Desktop ChannelIconDropdown as a sheet: search, grouped grid, "Default".
struct ChannelIconSheet: View {
    let value: String?
    let onPick: (String?) -> Void
    @State private var q = ""
    private var groups: [(String, [String])] {
        let t = q.trimmingCharacters(in: .whitespaces).lowercased()
        return ChannelIcons.groups.map { g in (g.0, g.1.filter { t.isEmpty || $0.lowercased().contains(t) || g.0.lowercased().contains(t) }) }.filter { !$0.1.isEmpty }
    }
    var body: some View {
        VStack(spacing: 8) {
            HStack(spacing: 8) {
                ClInput(text: $q, placeholder: "Search icons…")
                ClButton("Default", variant: value == nil ? .primary : .ghost, size: .sm) { onPick(nil) }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 6) {
                    if groups.isEmpty { ClText("No icons match that search.", Cl.Roles.caption, tone: .tertiary) }
                    ForEach(groups, id: \.0) { g in
                        ClText(g.0, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.top, 6)
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 48), spacing: 4)], spacing: 4) {
                            ForEach(g.1, id: \.self) { k in ClTracked {
                                let on = value == k
                                Button { onPick(k) } label: {
                                    ClIconView(icon: ChannelIcons.all[k] ?? .hash, size: 22, color: on ? Cl.Colors.lume : Cl.Colors.muted)
                                        .frame(width: 48, height: 48)
                                        .background(on ? Cl.Colors.lumeTint : .clear, in: RoundedRectangle(cornerRadius: 12))
                                        .overlay(RoundedRectangle(cornerRadius: 12).stroke(on ? Cl.Colors.lume : .clear, lineWidth: 1.5))
                                }
                                .buttonStyle(.plain).accessibilityLabel("\(k) icon" + (on ? ", selected" : ""))
                            }}
                        }
                    }
                }
            }
        }
        .padding(16).background(Cl.Colors.deep.ignoresSafeArea()).presentationDetents([.medium, .large])
    }
}

/// Desktop CallNamingSection: the "Call names" policy of a Calls channel.
struct CallNamingCard: View {
    @Binding var value: CallNamingFfi
    let channelName: String
    var body: some View {
        let channel = channelName.trimmingCharacters(in: .whitespaces).isEmpty ? "General" : channelName.trimmingCharacters(in: .whitespaces)
        let error = callNamingFormError(d: value)
        let preview = callNamingPreview(d: value, host: "Alex", channel: channel, game: "Elden Ring")
        AdminCard(title: "Call names") {
            ClToggle(isOn: Binding(get: { value.locked }, set: { value.locked = $0 }), label: "Never change call names", description: "Calls keep the name they start with: no game names, no renaming.")
            ClText("Name new calls", Cl.Roles.caption, tone: .tertiary)
            ForEach([("host", "Starter’s name: “Alex’s Call”"), ("numbered", "Channel name + number: “\(channel) 2”"), ("fixed", "Always the same name"), ("template", "Custom pattern")], id: \.0) { o in
                ClListRow(title: o.1, compact: true, chevron: false, onTap: { value.style = o.0 }) { ClIconView(icon: value.style == o.0 ? .check : .dot, size: 16, color: value.style == o.0 ? Cl.Colors.lume : Cl.Colors.faint) }
            }
            if value.style == "fixed" { ClInput(text: Binding(get: { value.fixedName }, set: { value.fixedName = String($0.prefix(60)) }), placeholder: "\(channel) (leave empty to use the channel name)") }
            if value.style == "template" {
                ClInput(text: Binding(get: { value.template }, set: { value.template = String($0.prefix(60)) }), placeholder: "{channel} {n}")
                HStack(spacing: 6) {
                    ClText("Insert", Cl.Roles.caption, tone: .tertiary)
                    ForEach(["{host}", "{channel}", "{n}"], id: \.self) { t in ClButton(t, variant: .ghost, size: .sm) { value.template = String((value.template + t).prefix(60)) } }
                }
                ClText("starter · channel · lowest free number", Cl.Roles.caption, tone: .tertiary)
            }
            ClToggle(isOn: Binding(get: { value.gameReplace && !value.locked }, set: { value.gameReplace = $0 }), label: "Show the game being played",
                     description: value.locked ? "Off while “Never change call names” is on." : "The call is titled with the game while at least half of it plays the same one.")
                .disabled(value.locked)
            ClToggle(isOn: Binding(get: { value.starterCanRename && !value.locked }, set: { value.starterCanRename = $0 }), label: "Call starters can rename their call",
                     description: value.locked ? "Off while “Never change call names” is on." : "Off: only people who can manage this channel rename calls.")
                .disabled(value.locked)
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            else { ClText("Example: \(preview.start)" + (preview.whilePlaying.map { " → \($0) while playing Elden Ring" } ?? (value.locked ? " — never changes" : " — stays the same while playing")), Cl.Roles.caption, tone: .tertiary) }
        }
    }
}
