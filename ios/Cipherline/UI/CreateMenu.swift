import SwiftUI

// THE "ADD" MENU (owner 2026-11-20: "if you tap the plus button on a category it should give you all the options in a
// menu"; "call categories are missing a plus button"). Twin of Android CreateMenu.kt: ONE list for every place that
// creates something — a category's / sub-category's / Calls category's +, the Calls header's +, the server's "Create…",
// a category's long-press "Add here" and Organise's Add — decided by the core (`create_menu`: desktop's buildAddMenu /
// blank-space / Calls-panel menus, only what the server accepts there). iOS style: the system pop-up menu (as Organise
// already used). No entries = no permission (no +); one entry = the + goes straight to its form.

/// `where_`: `top` | `calls` | `cat:<id>` (any category / sub-category / Calls category).
func createEntries(_ serverId: String, _ where_: String) -> [CreateEntryFfi] { Core.shared.engine.createMenu(serverId: serverId, whereKey: where_) }

func createEntrySymbol(_ action: String) -> String {
    switch action {
    case "channel": return "number"
    case "calls_channel": return "speaker.wave.2"
    case "category", "calls_category": return "folder"
    case "subcategory": return "folder.badge.plus"
    default: return "minus"
    }
}

extension TreeActions {
    /// Open the form an entry stands for, in its place.
    func run(_ e: CreateEntryFfi) {
        switch e.action {
        case "channel": createChannel(e.container)
        case "calls_channel": createCallsChannel(e.container)
        case "category": createCategory()
        case "calls_category": createCallsCategory()
        case "subcategory": if let c = e.container { createSub(c) }
        case "calls_divider": addCallsDivider(e.container)
        default: addDivider(e.container)
        }
    }
}

/// The entries as menu buttons (inside a Menu / contextMenu / Section).
struct CreateMenuItems: View {
    let entries: [CreateEntryFfi]
    let act: TreeActions
    var body: some View {
        ForEach(entries, id: \.action) { e in Button { act.run(e) } label: { Label(e.label, systemImage: createEntrySymbol(e.action)) } }
    }
}

/// nav-ios: the entries for `where_`, read when the menu is built (inside a context menu / Menu), not in the body of the row carrying it.
struct CreateMenuItemsFor: View {
    let serverId: String
    let where_: String
    let act: TreeActions
    var body: some View { CreateMenuItems(entries: createEntries(serverId, where_), act: act) }
}

/// nav-ios: one server column's Add-menu entries, kept until the column reads its channel tree again (the core read them from the server's
/// whole layout on the main thread, once per "+" on every body of the column).
@MainActor final class CreateMenuCache {
    private var m: [String: [CreateEntryFfi]] = [:]
    func entries(_ serverId: String, _ where_: String) -> [CreateEntryFfi] {
        if let e = m[where_] { return e }
        let e = createEntries(serverId, where_); m[where_] = e; return e
    }
    func clear() { m.removeAll() }
}

/// A "+" that opens the Add menu for `where_` (one entry: straight to it; none: nothing drawn).
struct CreatePlusButton: View {
    let serverId: String
    let where_: String
    let name: String
    let act: TreeActions
    var size: CGFloat = 16
    var color: Color = Cl.Colors.muted
    var frame: CGFloat = 40
    /// nav-ios: the server column's cache (nil elsewhere: read each body, as before).
    var cache: CreateMenuCache? = nil
    var body: some View {
        let entries = cache?.entries(serverId, where_) ?? createEntries(serverId, where_)
        let glyph = ClIconView(icon: .plus, size: size, color: color).frame(width: frame, height: frame).contentShape(Rectangle())
        if entries.count == 1 {
            Button { act.run(entries[0]) } label: { glyph }.buttonStyle(.plain).accessibilityLabel("Add to \(name)")
        } else if !entries.isEmpty {
            Menu { Section("Add to \(name)") { CreateMenuItems(entries: entries, act: act) } } label: { glyph }.accessibilityLabel("Add to \(name)")
        }
    }
}
